//! Passive, bounded native router load telemetry. No model requests or raw
//! native arguments/paths leave this cache.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress {
    pub load_progress: u32,
    pub load_stage: String,
}
#[derive(Default)]
pub(super) struct Cache {
    epoch: Option<u64>,
    entries: BTreeMap<String, Progress>,
}
type Shared = Arc<Mutex<Cache>>;

fn supported(route: &GatewayRoute) -> bool {
    route.private_catalog.as_deref().unwrap_or(&route.catalog)["data"].as_array().is_some_and(|rows|
        rows.iter().any(|row| row["h_studio"]["schema_version"] == 1
            && row["h_studio"]["provider"]["features"].as_array().is_some_and(|features|
                features.iter().any(|feature| feature == "model-load-status"))))
}

fn parsed(value: &Value) -> Option<Progress> {
    let current = value["current"].as_str()?;
    let stage = match current { "text_model" => "model", "mmproj_model" => "projector", "spec_model" => "draft", _ => return None };
    let stages = value["stages"].as_array()?;
    if stages.len() > 3 || !stages.iter().any(|stage| stage.as_str() == Some(current)) { return None; }
    let fraction = value["value"].as_f64().filter(|value| value.is_finite() && (0.0..=1.0).contains(value))?;
    Some(Progress {load_progress: (fraction * 100.0).floor() as u32, load_stage: stage.into()})
}
pub(super) fn get(cache: &Shared, route: &GatewayRoute, alias: &str, state: &str) -> Option<Progress> {
    let mut cache = cache.lock().ok()?;
    if cache.epoch != Some(route.backend_epoch) { cache.epoch = Some(route.backend_epoch); cache.entries.clear(); }
    let catalog=route.private_catalog.as_deref().unwrap_or(&route.catalog);
    cache.entries.retain(|id,_|catalog["data"].as_array().is_some_and(|rows|rows.iter().any(|row|row["id"]==id.as_str())));
    if state != "loading" { cache.entries.remove(alias); return None; }
    cache.entries.get(alias).cloned()
}
fn apply(cache: &Shared, route: &GatewayRoute, event: &Value) {
    let Some(alias) = event["model"].as_str().filter(|alias| !alias.is_empty() && alias.len() <= 256) else { return };
    let catalog = route.private_catalog.as_deref().unwrap_or(&route.catalog);
    if !catalog["data"].as_array().is_some_and(|rows| rows.iter().any(|row| row["id"] == alias)) { return; }
    if event["event"] != "status_change" && event["event"] != "model_status" { return; }
    let Ok(mut cache) = cache.lock() else { return };
    if cache.epoch != Some(route.backend_epoch) {cache.epoch = Some(route.backend_epoch); cache.entries.clear();}
    let data = &event["data"];
    if data["status"] == "loading" {
        if let Some(progress) = parsed(&data["progress"]) {
            if cache.entries.len() < 256 || cache.entries.contains_key(alias) {cache.entries.insert(alias.into(), progress);}
        } else {cache.entries.remove(alias);}
    } else {cache.entries.remove(alias);}
}

pub(super) async fn watch(client: reqwest::Client, route: Arc<std::sync::RwLock<Arc<GatewayRoute>>>, cache: Shared) {
    loop {
        let Ok(current) = route.read().map(|route| route.clone()) else {return};
        if let Ok(mut data)=cache.lock(){data.epoch=Some(current.backend_epoch);data.entries.clear();}
        if current.backend.is_empty() || !supported(&current) {tokio::time::sleep(Duration::from_millis(500)).await;continue;}
        let stream = tokio::time::timeout(Duration::from_secs(3), client.get(format!("{}/models/sse", current.backend))
            .timeout(Duration::from_secs(60)).send()).await;
        if let Some(mut response) = stream.ok().and_then(Result::ok).filter(|response| response.status().is_success()) {
            let mut pending = Vec::new();
            loop {
                let Ok(active) = route.read().map(|route| route.clone()) else {return};
                if active.backend_epoch != current.backend_epoch || active.backend != current.backend || !supported(&active) {break;}
                match tokio::time::timeout(Duration::from_secs(1), response.chunk()).await {
                    Err(_) => continue,
                    Ok(Ok(Some(chunk))) => {
                        let Ok(active)=route.read().map(|route|route.clone()) else{return};
                        if active.backend_epoch != current.backend_epoch || active.backend != current.backend || !supported(&active) {break;}
                        if pending.len().saturating_add(chunk.len()) > 64*1024 {break;}
                        pending.extend_from_slice(&chunk);
                        while let Some(end) = pending.windows(2).position(|pair| pair == b"\n\n") {
                            let frame:Vec<_> = pending.drain(..end+2).collect();
                            for line in frame.split(|byte| *byte == b'\n') {
                                if let Some(data) = line.strip_prefix(b"data: ") {
                                    if let Ok(event) = serde_json::from_slice::<Value>(data) {apply(&cache, &active, &event);}
                                }
                            }
                        }
                    }
                    _ => break,
                }
            }
        }
        if let Ok(mut data)=cache.lock(){if data.epoch==Some(current.backend_epoch){data.entries.clear();}}
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sanitizes_staged_progress_and_resets_on_terminal_state_and_backend_change() {
        let route=GatewayRoute {backend:"http://127.0.0.1:1".into(),backend_epoch:1,catalog:Arc::new(json!({"data":[{"id":"one"}]})),private_catalog:None};
        let cache=Shared::default();
        apply(&cache,&route,&json!({"model":"one","event":"status_change","data":{"status":"loading","progress":{"current":"text_model","stages":["text_model"],"value":0.42,"path":"private"}}}));
        let progress=get(&cache,&route,"one","loading").unwrap();
        assert_eq!(progress.load_progress,42);assert_eq!(progress.load_stage,"model");assert!(!serde_json::to_string(&progress).unwrap().contains("private"));
        assert!(get(&cache,&route,"one","loaded").is_none());
        for value in [json!(-1),json!(2),json!("0.5"),Value::Null] {assert!(parsed(&json!({"current":"text_model","stages":["text_model"],"value":value})).is_none());}
        assert!(parsed(&json!({"current":"unknown","stages":["unknown"],"value":0.5})).is_none());
        assert!(parsed(&json!({"current":"mmproj_model","stages":["text_model"],"value":0.5})).is_none());
        let event=json!({"model":"one","event":"status_change","data":{"status":"loading","progress":{"current":"text_model","stages":["text_model"],"value":1}}});
        apply(&cache,&route,&event);
        apply(&cache,&route,&json!({"model":"one","event":"model_status","data":{"status":"loading"}}));
        assert!(get(&cache,&route,"one","loading").is_none(),"A new load with no counter must clear the old percentage");
        apply(&cache,&route,&event);
        let replacement=GatewayRoute {backend_epoch:2,..route};
        assert!(get(&cache,&replacement,"one","loading").is_none(),"A restarted backend must not inherit old progress");
        apply(&cache,&replacement,&event);
        let removed=GatewayRoute {catalog:Arc::new(json!({"data":[]})),..replacement};
        assert!(get(&cache,&removed,"one","loading").is_none(),"Removed catalog aliases must drop their progress");
    }

    #[tokio::test]
    async fn native_sse_is_passive_sanitized_and_drops_with_the_api_owner() {
        use axum::{body::Body, extract::Request, http::Response, routing::any};
        use std::sync::atomic::{AtomicUsize,Ordering};
        struct Guard(Arc<AtomicUsize>);impl Drop for Guard {fn drop(&mut self){self.0.fetch_sub(1,Ordering::SeqCst);}}
        let phase=Arc::new(AtomicUsize::new(0));let active=Arc::new(AtomicUsize::new(0));let writes=Arc::new(AtomicUsize::new(0));
        let p=phase.clone();let a=active.clone();let w=writes.clone();
        let router=Router::new().fallback(any(move|request:Request|{let phase=p.clone();let active=a.clone();let writes=w.clone();async move{
            if request.method()!=Method::GET {writes.fetch_add(1,Ordering::SeqCst);return Response::new(Body::empty());}
            if request.uri().path()=="/models/sse" {
                active.fetch_add(1,Ordering::SeqCst);
                let stream=futures_util::stream::unfold((phase,Guard(active)),|(phase,guard)|async move {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    let value=phase.load(Ordering::SeqCst);
                    let frame=if value==0 {": heartbeat\n\n".to_owned()} else {
                        let stage=if value==3 {"mmproj_model"}else{"text_model"};
                        let progress=if value==4 {1.0}else if value==3 {0.75}else{0.42};
                        format!("data: {}\n\n",json!({"model":"one","event":"status_change","data":{"status":if value==2 {"loaded"}else{"loading"},"progress":{"stages":["text_model","mmproj_model"],"current":stage,"value":progress,"privatePath":"SECRET"},"args":["SECRET"]}}))
                    };
                    Some((Ok::<_,std::convert::Infallible>(frame),(phase,guard)))
                });
                return Response::builder().header("content-type","text/event-stream").body(Body::from_stream(stream)).unwrap();
            }
            let status=match phase.load(Ordering::SeqCst){0=>"unloaded",2=>"loaded",_=>"loading"};
            let body=if request.uri().path()=="/models" {json!({"data":[{"id":"one","status":{"value":status,"args":["SECRET"]}}]})}
                else {json!({"default_generation_settings":{"n_ctx":8192}})};
            Response::builder().header("content-type","application/json").body(Body::from(body.to_string())).unwrap()
        }}));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let task=tokio::spawn(async move{axum::serve(listener,router).await.unwrap()});
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let catalog=json!({"data":[{"id":"one","h_studio":{"schema_version":1,"provider":{"features":["model-load-status"]}}}]});
        let api=ApiServer::start(listener,backend,catalog).unwrap();
        let client=reqwest::Client::new();
        let read=||async{client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json::<Value>().await.unwrap()};
        let unloaded=read().await;assert_eq!(unloaded["data"][0]["h_studio"]["runtime"]["state"],"unloaded");
        assert!(unloaded["data"][0]["h_studio"]["runtime"].get("loadProgress").is_none());
        for (value,percent,stage) in [(1,42,"model"),(3,75,"projector"),(4,100,"model")] {
            phase.store(value,Ordering::SeqCst);
            let seen=tokio::time::timeout(Duration::from_secs(5),async{loop{let state=read().await;
                if state["data"][0]["h_studio"]["runtime"]["loadProgress"]==percent {break state;}
                tokio::time::sleep(Duration::from_millis(25)).await;
            }}).await.unwrap();
            assert_eq!(seen["data"][0]["h_studio"]["runtime"]["state"],"loading");
            assert_eq!(seen["data"][0]["h_studio"]["runtime"]["loadStage"],stage);
            assert!(!seen.to_string().contains("SECRET"));
        }
        phase.store(2,Ordering::SeqCst);let loaded=read().await;
        assert_eq!(loaded["data"][0]["h_studio"]["runtime"]["state"],"loaded");
        assert!(loaded["data"][0]["h_studio"]["runtime"].get("loadProgress").is_none());
        assert_eq!(writes.load(Ordering::SeqCst),0);
        drop(api);
        tokio::time::timeout(Duration::from_secs(3),async{while active.load(Ordering::SeqCst)!=0{tokio::time::sleep(Duration::from_millis(40)).await;}}).await.unwrap();
        task.abort();
    }

    #[tokio::test]
    #[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
    async fn real_cold_model_reports_native_progress_without_passive_autoload() {
        let model=std::path::PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap()).canonicalize().unwrap();
        let root=std::env::temp_dir().join(format!("hstudio-native-load-progress-{}",uuid::Uuid::new_v4()));
        struct Cleanup {core:crate::CoreState,path:std::path::PathBuf}
        impl Drop for Cleanup {fn drop(&mut self){let _=self.core.stop_runner();let _=std::fs::remove_dir_all(&self.path);}}
        let port=TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let settings=Settings {api_port:port,context_size:1024,gpu_layers:"0".into(),device:"none".into(),
            memory_protection_mode:crate::settings::MemoryProtectionMode::Off,model_idle_timeout_seconds:0,
            download_directory:root.join("downloads").to_string_lossy().into(),
            model_directories:vec![model.parent().unwrap().to_string_lossy().into()],
            model_profiles:vec![crate::settings::ModelProfile{id:"native-progress".into(),api_alias:"native-progress".into(),
                model_path:model.to_string_lossy().into(),..Default::default()}],..Default::default()};
        crate::settings::save(&root.join("settings.json"),&settings).unwrap();
        let resources=std::env::var_os("H_STUDIO_TEST_RESOURCES").map(std::path::PathBuf::from)
            .unwrap_or_else(||std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
        let core=crate::CoreState::new(root.clone(),resources).unwrap();
        let _cleanup=Cleanup {core:core.clone(),path:root};
        core.start_runner().unwrap();
        let client=reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(10)).build().unwrap();
        let base=core.endpoint().unwrap();
        let get_catalog=||async{client.get(format!("{base}/v1/models")).send().await.unwrap().json::<Value>().await.unwrap()};
        tokio::time::timeout(Duration::from_secs(15),async{loop{
            let value=get_catalog().await;
            if value["data"][0]["h_studio"]["runtime"]["state"]=="unloaded"{break;}
            tokio::time::sleep(Duration::from_millis(50)).await;
        }}).await.unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let initial=get_catalog().await;
        assert_eq!(initial["data"][0]["h_studio"]["runtime"]["state"],"unloaded");
        let loading_core=core.clone();
        let load=tokio::spawn(async move{crate::provider_control::change(loading_core,"native-progress".into(),true).await});
        let mut seen=Vec::new();
        tokio::time::timeout(Duration::from_secs(30),async{loop{
            let catalog=get_catalog().await;let runtime=&catalog["data"][0]["h_studio"]["runtime"];
            if let Some(progress)=runtime["loadProgress"].as_u64(){
                assert!(progress<=100);assert_eq!(runtime["loadStage"],"model");
                assert_eq!(runtime["state"],"loading");seen.push(progress);
            }
            if runtime["state"]=="loaded"{assert!(runtime.get("loadProgress").is_none());break;}
            tokio::time::sleep(Duration::from_millis(5)).await;
        }}).await.unwrap();
        load.await.unwrap().unwrap();
        assert!(!seen.is_empty(),"The bundled native runtime must expose at least one genuine callback");
        println!("Native cold-load percentages: {seen:?}");
    }
}
