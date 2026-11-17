//! Passive model-state observation during an explicitly submitted turn.
//! Lifecycle markers stay in the transcript and never enter model context.
use super::*;

async fn loading_snapshot(target:&AgentTarget,client:&reqwest::Client)->Option<(String,Option<u32>,Option<String>)> {
    let mut response=client.get(format!("{}/models",target.api_base())).headers(target.headers.clone())
        .timeout(Duration::from_secs(3)).send().await.ok()?;
    if !response.status().is_success(){return None;}
    let mut bytes=Vec::new();
    while let Some(chunk)=response.chunk().await.ok()? {
        if bytes.len().saturating_add(chunk.len())>2*1024*1024{return None;}bytes.extend_from_slice(&chunk);
    }
    let value:Value=serde_json::from_slice(&bytes).ok()?;
    let row=value["data"].as_array()?.iter().find(|row|row["id"].as_str()==Some(&target.profile_alias))?;
    if row["h_studio"]["schema_version"]!=1{return None;}
    let runtime=&row["h_studio"]["runtime"];
    let state=runtime["state"].as_str()?;
    if !["loading","unloaded","sleeping","unloading"].contains(&state){return None;}
    let name=row["name"].as_str().unwrap_or(&target.profile_alias).chars().filter(|c|!c.is_control()).take(256).collect();
    let stage=(state=="loading").then(||runtime["loadStage"].as_str()).flatten()
        .filter(|stage|["model","projector","draft"].contains(stage)).map(str::to_owned);
    let progress=stage.as_ref().and_then(|_|runtime["loadProgress"].as_u64()).filter(|value|*value<=100).map(|value|value as u32);
    Some((name,progress,stage))
}

impl AgentManager {
    pub(super) async fn observe_model_loading(
        &self, id: &str, target: &AgentTarget, client: &reqwest::Client,
        app: Option<&AppHandle>, run: &str, cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), String> {
        if !target.supports("model-load-status") { return Ok(()); }
        let name = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            result = loading_snapshot(target,client) => result,
        };
        if let Some((name,progress,stage)) = name {
            let current = self.get(id)?;
            if current.messages.iter().rev().take_while(|m| m.role != "user").any(|m| m.model_load_status.as_deref() == Some("loading")) { return Ok(()); }
            let mut marker = AgentMessage::text("model_load", name);
            marker.model_load_status = Some("loading".into());
            marker.model_load_progress=progress;marker.model_load_stage=stage;
            self.update(id, |session| session.messages.push(marker))?;
            emit(app, id, run, "model_loading", None, None);
        }
        Ok(())
    }

    pub(super) async fn follow_model_loading(&self,id:&str,target:&AgentTarget,client:&reqwest::Client,
        app:Option<&AppHandle>,run:&str,mut cancel:watch::Receiver<bool>) {
        loop {
            tokio::select!{biased; _=cancel.changed()=>return,_=tokio::time::sleep(Duration::from_millis(400))=>{}}
            let marker=self.sessions.lock().ok().and_then(|sessions|sessions.get(id).and_then(|session|
                session.messages.iter().rev().take_while(|m|m.role!="user")
                    .find(|m|m.model_load_status.as_deref()==Some("loading")).map(|m|m.id.clone())));
            let Some(marker)=marker else {continue};
            let Some((_,progress,stage))=loading_snapshot(target,client).await else{continue};
            // UI telemetry is transient until the load reaches its terminal
            // state; do not rewrite a potentially large chat every 400ms.
            let changed=self.sessions.lock().ok().and_then(|mut sessions|sessions.get_mut(id).and_then(|session|{
                let message=session.messages.iter_mut().rev().take_while(|m|m.role!="user")
                    .find(|m|m.id==marker && m.model_load_status.as_deref()==Some("loading"))?;
                let changed=message.model_load_progress!=progress||message.model_load_stage!=stage;
                message.model_load_progress=progress;message.model_load_stage=stage;Some(changed)
            })).unwrap_or(false);
            if changed{emit(app,id,run,"model_loading",None,None);}
        }
    }

    pub(super) fn model_ready(&self, id: &str, app: Option<&AppHandle>, run: &str) -> Result<(), String> {
        let session = self.get(id)?;
        let Some(marker) = session.messages.iter().rev().take_while(|m| m.role != "user")
            .find(|m| m.model_load_status.as_deref() == Some("loading")) else { return Ok(()); };
        let marker_id = marker.id.clone();
        self.update(id, |session| {
            if let Some(marker) = session.messages.iter_mut().find(|m| m.id == marker_id) {
                marker.model_load_status = Some("ready".into());
                marker.model_load_progress=None;marker.model_load_stage=None;
            }
        })?;
        emit(app, id, run, "model_ready", None, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::{to_bytes, Body}, extract::Request, http::{Response, StatusCode}, routing::any, Router};
    use std::sync::atomic::AtomicU8;

    struct Fixture { directory: PathBuf, task: tokio::task::JoinHandle<()>, gateway: Option<crate::model_api::ApiServer>, endpoint: String, mode: Arc<AtomicU8>, loaded: Arc<AtomicBool>, reads:Arc<std::sync::atomic::AtomicUsize>, progress:Arc<AtomicU8> }
    impl Drop for Fixture { fn drop(&mut self) { self.gateway.take(); self.task.abort(); let _ = std::fs::remove_dir_all(&self.directory); } }
    async fn fixture() -> Fixture {
        let directory = std::env::temp_dir().join(format!("hstudio-model-loading-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let loaded = Arc::new(AtomicBool::new(false));
        let mode = Arc::new(AtomicU8::new(0));
        let reads=Arc::new(std::sync::atomic::AtomicUsize::new(0));let native_reads=reads.clone();
        let progress=Arc::new(AtomicU8::new(50));let native_progress=progress.clone();
        let engine = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", engine.local_addr().unwrap());
        let state = loaded.clone(); let result = mode.clone();
        let router = Router::new().fallback(any(move |request: Request| {
            let loaded = state.clone(); let mode = result.clone();
            let reads=native_reads.clone();
            let progress=native_progress.clone();
            async move {
                let path = request.uri().path().to_owned();
                let reply = |value: Value| Response::builder().header("content-type", "application/json").body(Body::from(value.to_string())).unwrap();
                if path == "/models" {
                    reads.fetch_add(1,Ordering::SeqCst);
                    return reply(json!({"data":[{"id":"fixture-model","status":{"value":if loaded.load(Ordering::SeqCst){"loaded"}else if mode.load(Ordering::SeqCst)==3 {"loading"}else{"unloaded"},"args":["secret-model-path"]}}]}));
                }
                if path=="/models/sse" {
                    let stream=futures_util::stream::unfold((loaded,mode,progress),|(loaded,mode,progress)|async move{
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let event=if mode.load(Ordering::SeqCst)==3 && !loaded.load(Ordering::SeqCst) {
                            format!("data: {}\n\n",json!({"model":"fixture-model","event":"status_change","data":{"status":"loading","progress":{"current":"text_model","stages":["text_model"],"value":f64::from(progress.load(Ordering::SeqCst))/100.0}}}))
                        }else{": heartbeat\n\n".into()};
                        Some((Ok::<_,std::convert::Infallible>(event),(loaded,mode,progress)))
                    });
                    return Response::builder().header("content-type","text/event-stream").body(Body::from_stream(stream)).unwrap();
                }
                if request.method() == axum::http::Method::GET {
                    return if path == "/props" {
                        reply(json!({"is_sleeping":false,"default_generation_settings":{"n_ctx":16384}}))
                    } else {
                        Response::builder().status(StatusCode::NOT_FOUND).body(Body::empty()).unwrap()
                    };
                }
                let body: Value = serde_json::from_slice(&to_bytes(request.into_body(), 1024*1024).await.unwrap()).unwrap();
                assert!(body["messages"].as_array().unwrap().iter().all(|message| message["role"] != "model_load"));
                if path == "/v1/chat/completions/input_tokens" {
                    tokio::time::sleep(Duration::from_millis(if mode.load(Ordering::SeqCst)==3{2000}else{150})).await;
                    if mode.load(Ordering::SeqCst) != 1 { loaded.store(true, Ordering::SeqCst); return reply(json!({"input_tokens":300})); }
                } else if path == "/v1/chat/completions" && mode.load(Ordering::SeqCst) != 1 {
                    return reply(json!({"choices":[{"message":{"content":"Hello"},"finish_reason":"stop"}],"usage":{"prompt_tokens":300,"completion_tokens":1}}));
                }
                Response::builder().status(StatusCode::SERVICE_UNAVAILABLE).body(Body::from("Model failed to load")).unwrap()
            }
        }));
        let task = tokio::spawn(async move { axum::serve(engine, router).await.unwrap(); });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let settings = crate::settings::Settings { context_size:16384, model_profiles:vec![crate::settings::ModelProfile {id:"fixture".into(),api_alias:"fixture-model".into(),name:"Fixture model".into(),model_path:"not-a-real-model.gguf".into(),..Default::default()}],..Default::default()};
        let gateway = Some(crate::model_api::ApiServer::start(listener, backend, crate::model_api::catalog(&settings)).unwrap());
        Fixture { directory, task, gateway, endpoint, mode, loaded, reads, progress }
    }
    async fn finish(manager: &AgentManager, id: &str) -> AgentSession {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop { let session=manager.get(id).unwrap(); if session.status != "running" { return session; } tokio::time::sleep(Duration::from_millis(10)).await; }
        }).await.unwrap()
    }
    #[tokio::test]
    async fn cold_and_warm_hstudio_models_have_truthful_token_free_lifecycle() {
        for external in [false,true] {
            let fixture = fixture().await;
            let manager = Arc::new(AgentManager::new(&fixture.directory).unwrap());
            let session = if external {
                let model = manager.providers.save(serde_json::from_value(json!({"providerId":"test","providerName":"Unrelated display name","baseUrl":format!("{}/v1",fixture.endpoint),"modelId":"fixture-model","displayName":"Remote model"})).unwrap()).unwrap();
                let model = manager.providers.refresh_metadata(&model.id).await.unwrap();
                assert!(model.metadata.unwrap().provider.unwrap().supports("model-load-status"));
                manager.create_selection(String::new(),String::new(),Some(model.id)).unwrap()
            } else { manager.create(String::new(),"fixture-model".into()).unwrap() };
            let target = || if external {manager.providers.target(session.external_model_id.as_deref().unwrap()).unwrap()} else {AgentTarget::internal(fixture.endpoint.clone(),"fixture-model".into(),16384)};
            let catalog:Value=reqwest::get(format!("{}/v1/models",fixture.endpoint)).await.unwrap().json().await.unwrap();
            assert_eq!(catalog["data"][0]["h_studio"]["runtime"]["state"],"unloaded");
            assert!(!catalog.to_string().contains("secret-model-path"));
            assert!(!fixture.loaded.load(Ordering::SeqCst));
            manager.send(None,session.id.clone(),"Hello".into(),target()).unwrap();
            let saved=finish(&manager,&session.id).await;
            assert_eq!(saved.status,"idle");
            let markers:Vec<_>=saved.messages.iter().filter(|m|m.role=="model_load").collect();
            assert_eq!(markers.len(),1);assert_eq!(markers[0].content,"Fixture model");assert_eq!(markers[0].model_load_status.as_deref(),Some("ready"));
            assert!(manager.request_messages(&saved).iter().all(|m|m["role"]!="model_load"));
            assert!(fixture.loaded.load(Ordering::SeqCst));
            manager.send(None,session.id.clone(),"Again".into(),target()).unwrap();
            let saved=finish(&manager,&session.id).await;
            assert_eq!(saved.messages.iter().filter(|m|m.role=="model_load").count(),1);
        }
    }
    #[tokio::test]
    async fn failed_load_never_claims_ready() {
        let fixture=fixture().await;fixture.mode.store(1,Ordering::SeqCst);
        let manager=Arc::new(AgentManager::new(&fixture.directory).unwrap());
        let session=manager.create(String::new(),"fixture-model".into()).unwrap();
        manager.send(None,session.id.clone(),"Hello".into(),AgentTarget::internal(fixture.endpoint.clone(),"fixture-model".into(),16384)).unwrap();
        tokio::time::timeout(Duration::from_secs(5),async{loop{
            if manager.get(&session.id).unwrap().messages.iter().any(|m|m.model_load_status.as_deref()==Some("loading")){break;}
            tokio::time::sleep(Duration::from_millis(2)).await;
        }}).await.unwrap();
        manager.update(&session.id,|s|{for message in &mut s.messages{if message.model_load_status.as_deref()==Some("loading"){
            message.model_load_progress=Some(50);message.model_load_stage=Some("model".into());
        }}}).unwrap();
        let saved=finish(&manager,&session.id).await;assert_eq!(saved.status,"error");
        assert!(saved.messages.iter().any(|m|m.model_load_status.as_deref()==Some("failed")));
        assert!(!saved.messages.iter().any(|m|m.model_load_status.as_deref()==Some("ready")));
        assert!(saved.messages.iter().filter(|m|m.role=="model_load").all(|m|m.model_load_progress.is_none()&&m.model_load_stage.is_none()));
    }
    #[tokio::test]
    async fn cancelling_a_load_leaves_an_interrupted_marker() {
        let fixture=fixture().await;fixture.mode.store(3,Ordering::SeqCst);
        let manager=Arc::new(AgentManager::new(&fixture.directory).unwrap());
        let session=manager.create(String::new(),"fixture-model".into()).unwrap();
        manager.send(None,session.id.clone(),"Hello".into(),AgentTarget::internal(fixture.endpoint.clone(),"fixture-model".into(),16384)).unwrap();
        tokio::time::timeout(Duration::from_secs(5),async {
            loop { if manager.get(&session.id).unwrap().messages.iter().any(|m|m.model_load_status.as_deref()==Some("loading")&&m.model_load_progress==Some(50)) { break; } tokio::time::sleep(Duration::from_millis(2)).await; }
        }).await.unwrap();
        manager.cancel(&session.id).unwrap();
        let saved=finish(&manager,&session.id).await;
        assert_eq!(saved.status,"cancelled");
        assert!(saved.messages.iter().any(|m|m.model_load_status.as_deref()==Some("cancelled")));
        assert!(saved.messages.iter().filter(|m|m.role=="model_load").all(|m|m.model_load_progress.is_none()&&m.model_load_stage.is_none()));
        tokio::time::sleep(Duration::from_millis(100)).await;let reads=fixture.reads.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(500)).await;assert_eq!(fixture.reads.load(Ordering::SeqCst),reads);
    }
    #[tokio::test]
    async fn progress_flows_during_pending_load_without_writing_history_or_polling_after_finish() {
        for external in [false,true] {
            let fixture=fixture().await;fixture.mode.store(3,Ordering::SeqCst);
            let manager=Arc::new(AgentManager::new(&fixture.directory).unwrap());
            let session=if external {
                let model=manager.providers.save(serde_json::from_value(json!({"providerId":"test","providerName":"Remote","baseUrl":format!("{}/v1",fixture.endpoint),"modelId":"fixture-model","displayName":"Remote model"})).unwrap()).unwrap();
                let model=manager.providers.refresh_metadata(&model.id).await.unwrap();
                manager.create_selection(String::new(),String::new(),Some(model.id)).unwrap()
            }else{manager.create(String::new(),"fixture-model".into()).unwrap()};
            let target=if external{manager.providers.target(session.external_model_id.as_deref().unwrap()).unwrap()}else{AgentTarget::internal(fixture.endpoint.clone(),"fixture-model".into(),16384)};
            manager.send(None,session.id.clone(),"Hello".into(),target).unwrap();
            let working=tokio::time::timeout(Duration::from_secs(5),async{loop{let saved=manager.get(&session.id).unwrap();
                if saved.messages.iter().any(|message|message.model_load_progress==Some(50)){break saved;}
                tokio::time::sleep(Duration::from_millis(20)).await;
            }}).await.unwrap();
            let marker=working.messages.iter().find(|message|message.model_load_progress==Some(50)).unwrap();
            assert_eq!(marker.model_load_stage.as_deref(),Some("model"));assert_eq!(marker.model_load_status.as_deref(),Some("loading"));
            assert!(!fixture.loaded.load(Ordering::SeqCst));
            let history=manager.directory.join(format!("{}.json",session.id));let before=std::fs::read(&history).unwrap();
            fixture.progress.store(75,Ordering::SeqCst);
            tokio::time::timeout(Duration::from_secs(2),async{loop{
                if manager.get(&session.id).unwrap().messages.iter().any(|message|message.model_load_progress==Some(75)){break;}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }}).await.unwrap();
            assert_eq!(std::fs::read(&history).unwrap(),before,"Transient updates must not rewrite the chat");
            fixture.progress.store(255,Ordering::SeqCst);
            tokio::time::timeout(Duration::from_secs(2),async{loop{
                if manager.get(&session.id).unwrap().messages.iter().any(|message|message.role=="model_load"&&message.model_load_status.as_deref()==Some("loading")&&message.model_load_progress.is_none()){break;}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }}).await.unwrap();
            assert!(!manager.request_messages(&working).iter().any(|message|message["role"]=="model_load"));
            let saved=finish(&manager,&session.id).await;assert_eq!(saved.status,"idle");
            let marker=saved.messages.iter().find(|message|message.role=="model_load").unwrap();
            assert_eq!(marker.model_load_status.as_deref(),Some("ready"));assert!(marker.model_load_progress.is_none());
            tokio::time::sleep(Duration::from_millis(100)).await;let reads=fixture.reads.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(500)).await;assert_eq!(fixture.reads.load(Ordering::SeqCst),reads);
        }
    }
}
