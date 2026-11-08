//! Request-scoped prompt evaluation telemetry. Markers never enter model input.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptProgress {
    pub status: String,
    pub total: u64,
    pub cached: u64,
    /// Native cursor includes cached tokens; cache is a subset, not an increment.
    pub processed: u64,
}
impl PromptProgress {
    pub(super) fn from_event(value: &Value) -> Option<Self> {
        let progress = value.get("prompt_progress")?;
        let total = progress["total"].as_u64().filter(|value| *value > 0)?;
        let cached = progress["cache"].as_u64()?;
        let processed = progress["processed"].as_u64()?;
        if cached > total || processed > total { return None; }
        Some(Self { status: if processed == total { "completed" } else { "reading" }.into(), total, cached, processed })
    }
}
enum AllocationRead {
    Ready(u32),
    Pending,
    Unavailable,
}

async fn read_allocated_context(target: &AgentTarget, client: &reqwest::Client) -> AllocationRead {
    let Ok(mut response) = client
        .get(format!("{}/models", target.api_base()))
        .headers(target.headers.clone())
        .timeout(Duration::from_secs(3))
        .send().await else { return AllocationRead::Pending; };
    if !response.status().is_success() {
        return if response.status().is_server_error() || response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            AllocationRead::Pending
        } else {
            AllocationRead::Unavailable
        };
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len().saturating_add(chunk.len()) > 2 * 1024 * 1024 {
                    return AllocationRead::Unavailable;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return AllocationRead::Pending,
        }
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { return AllocationRead::Unavailable; };
    let Some(rows) = value["data"].as_array() else { return AllocationRead::Unavailable; };
    let Some(row) = rows.iter().find(|row| row["id"].as_str() == Some(&target.profile_alias)) else {
        return AllocationRead::Pending;
    };
    if row["h_studio"]["schema_version"] != 1 { return AllocationRead::Unavailable; }
    if !matches!(row.pointer("/h_studio/runtime/state").and_then(Value::as_str), Some("loaded" | "running")) {
        return AllocationRead::Pending;
    }
    match row.pointer("/h_studio/model/contextTokens").and_then(Value::as_u64)
        .filter(|value| *value >= 512 && *value <= u32::MAX as u64) {
        Some(context) => AllocationRead::Ready(context as u32),
        None => AllocationRead::Pending,
    }
}

pub(super) async fn allocated_context(target: &AgentTarget, client: &reqwest::Client, cancel: &mut watch::Receiver<bool>) -> Result<Option<u32>, String> {
    cancelled(cancel)?;
    if !target.supports("model-load-status") { return Ok(None); }
    tokio::select! {
        _ = cancel.changed() => Err("Cancelled".into()),
        value = read_allocated_context(target, client) => Ok(match value {
            AllocationRead::Ready(context) => Some(context),
            AllocationRead::Pending | AllocationRead::Unavailable => None,
        }),
    }
}

/// The inference response can open before its allocation appears in the catalog.
/// Wait briefly for that metadata without starting or replaying any generation.
pub(super) async fn allocated_context_after_loading(target: &AgentTarget, client: &reqwest::Client, cancel: &mut watch::Receiver<bool>) -> Result<Option<u32>, String> {
    cancelled(cancel)?;
    if !target.supports("model-load-status") { return Ok(None); }
    if target.context_tokens > 0 { return allocated_context(target, client, cancel).await; }
    let refresh = async {
        loop {
            match read_allocated_context(target, client).await {
                AllocationRead::Ready(context) => return Some(context),
                AllocationRead::Unavailable => return None,
                AllocationRead::Pending => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };
    tokio::select! {
        _ = cancel.changed() => Err("Cancelled".into()),
        value = tokio::time::timeout(Duration::from_millis(1500), refresh) => Ok(value.unwrap_or(None)),
    }
}

impl AgentManager {
    pub(super) fn record_context_limit(&self, id: &str, context: u32) -> Result<(), String> {
        let mut all = self.sessions.lock().map_err(|_| "Agent state unavailable")?;
        let session = all.get_mut(id).ok_or("Session not found")?;
        session.usage.context_limit_tokens = (context >= 512).then_some(context);
        Ok(())
    }
    pub(super) fn prompt_progress(&self, id: &str, message_id: &str, event: &Value, app: Option<&AppHandle>, run: &str) -> Result<(), String> {
        let Some(progress) = PromptProgress::from_event(event) else { return Ok(()); };
        let marker_id = format!("prompt:{message_id}");
        let mut all = self.sessions.lock().map_err(|_| "Agent state unavailable")?;
        let session = all.get_mut(id).ok_or("Session not found")?;
        if let Some(marker) = session.messages.iter_mut().find(|message| message.id == marker_id) {
            if marker.prompt_progress.as_ref().is_some_and(|previous| previous.status != "reading" || (previous.total == progress.total && previous.processed >= progress.processed)) { return Ok(()); }
            marker.prompt_progress = Some(progress);
        } else {
            let Some(index) = session.messages.iter().position(|message| message.id == message_id) else { return Ok(()); };
            let mut marker = AgentMessage::text("prompt_read", String::new());
            marker.id = marker_id;
            marker.prompt_progress = Some(progress);
            session.messages.insert(index, marker);
        }
        drop(all);
        emit(app, id, run, "prompt_progress", None, None);
        Ok(())
    }
    pub(super) fn prompt_read_complete(&self, id: &str, message_id: &str, app: Option<&AppHandle>, run: &str) -> Result<(), String> {
        let marker_id = format!("prompt:{message_id}");
        let mut all = self.sessions.lock().map_err(|_| "Agent state unavailable")?;
        let session = all.get_mut(id).ok_or("Session not found")?;
        let Some(progress) = session.messages.iter_mut().find(|message| message.id == marker_id).and_then(|message| message.prompt_progress.as_mut()).filter(|progress| progress.status == "reading") else { return Ok(()); };
        progress.status = "completed".into();
        progress.processed = progress.total;
        drop(all);
        emit(app, id, run, "prompt_progress", None, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn allocation_refresh_waits_for_the_authenticated_remote_catalog_to_catch_up() {
        use axum::{extract::Request, routing::get, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let observed = reads.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/models", get(move |request: Request| {
                let attempt = observed.fetch_add(1, Ordering::Relaxed);
                async move {
                    assert_eq!(request.headers()["authorization"], "Bearer allocation-test");
                    assert!(request.uri().query().is_none());
                    Json(if attempt == 0 {
                        json!({"data":[]})
                    } else {
                        json!({"data":[{"id":"test","h_studio":{"schema_version":1,
                            "runtime":{"state":if attempt < 2 {"loading"} else {"loaded"}},
                            "model":{"contextTokens":105728}}}]})
                    })
                }
            }))).await.unwrap();
        });
        let mut target = AgentTarget::internal(endpoint.clone(), "test".into(), 0);
        target.external_model_id = Some("remote-test".into());
        target.endpoint = format!("{endpoint}/v1");
        target.headers.insert("authorization", "Bearer allocation-test".parse().unwrap());
        let (_tx, mut cancel) = watch::channel(false);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(allocated_context_after_loading(&target, &client, &mut cancel).await.unwrap(), Some(105728));
        assert_eq!(reads.load(Ordering::Relaxed), 3);
        server.abort();
    }

    #[tokio::test]
    async fn allocation_refresh_is_cancellable_during_a_stalled_read() {
        use axum::{routing::get, Json, Router};
        let (entered, entered_wait) = tokio::sync::oneshot::channel();
        let entered = Arc::new(Mutex::new(Some(entered)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/models", get(move || {
                let entered = entered.clone();
                async move {
                    let _ = entered.lock().unwrap().take().unwrap().send(());
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    Json(json!({"data":[]}))
                }
            }))).await.unwrap();
        });
        let target = AgentTarget::internal(endpoint, "test".into(), 0);
        let (tx, mut cancel) = watch::channel(false);
        let task = tokio::spawn(async move {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            allocated_context_after_loading(&target, &client, &mut cancel).await
        });
        entered_wait.await.unwrap();
        tx.send(true).unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_millis(500), task).await.unwrap().unwrap().unwrap_err(), "Cancelled");
        server.abort();
    }

    #[tokio::test]
    async fn allocation_refresh_skips_unsupported_providers_and_unavailable_routes() {
        use axum::{routing::get, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let observed = reads.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/models", get(move || {
                observed.fetch_add(1, Ordering::Relaxed);
                async { axum::http::StatusCode::NOT_FOUND }
            }))).await.unwrap();
        });
        let mut target = AgentTarget::internal(endpoint, "test".into(), 0);
        target.provider = None;
        let (_tx, mut cancel) = watch::channel(false);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(allocated_context_after_loading(&target, &client, &mut cancel).await.unwrap(), None);
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        target.provider = Some(crate::model_api::ProviderIdentity::hstudio());
        assert_eq!(allocated_context_after_loading(&target, &client, &mut cancel).await.unwrap(), None);
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        server.abort();
    }

    #[tokio::test]
    async fn allocation_refresh_has_a_total_deadline_and_honors_an_existing_cancellation() {
        use axum::{routing::get, Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/models", get(|| async {
                tokio::time::sleep(Duration::from_secs(20)).await;
                Json(json!({"data":[]}))
            }))).await.unwrap();
        });
        let target = AgentTarget::internal(endpoint, "test".into(), 0);
        let (tx, mut cancel) = watch::channel(false);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_secs(2), allocated_context_after_loading(&target, &client, &mut cancel)).await.unwrap().unwrap(), None);
        tx.send(true).unwrap();
        assert_eq!(allocated_context_after_loading(&target, &client, &mut cancel).await.unwrap_err(), "Cancelled");
        server.abort();
    }

    #[test]
    fn progress_uses_the_native_cursor_without_adding_cached_tokens_twice() {
        for event in [json!({}),json!({"prompt_progress":{"total":0,"cache":0,"processed":0}}),json!({"prompt_progress":{"total":10,"cache":5,"processed":11}}),json!({"prompt_progress":{"total":10,"cache":-1,"processed":1}})] { assert!(PromptProgress::from_event(&event).is_none()); }
        let progress=PromptProgress::from_event(&json!({"prompt_progress":{"total":100,"cache":20,"processed":30}})).unwrap();
        assert_eq!(progress.status,"reading");assert_eq!(progress.processed,30);
        assert_eq!(PromptProgress::from_event(&json!({"prompt_progress":{"total":100,"cache":20,"processed":100}})).unwrap().status,"completed");
        let warm=PromptProgress::from_event(&json!({"prompt_progress":{"total":100,"cache":90,"processed":95}})).unwrap();
        assert_eq!(warm.processed,95);assert_eq!(warm.status,"reading");
    }
    #[tokio::test]
    async fn prompt_progress_is_visible_during_prefill_without_becoming_context_or_usage() {
        use axum::{routing::{get, post}, Router, Json};
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let wait=Arc::new(Mutex::new(Some(wait)));
        let loaded=Arc::new(AtomicBool::new(false));let catalog_loaded=loaded.clone();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {
            axum::serve(listener,Router::new().route("/v1/models",get(move || {
                let loaded=catalog_loaded.load(Ordering::Acquire);
                async move {Json(json!({"data":[{"id":"test","h_studio":{"schema_version":1,"runtime":{"state":if loaded {"loaded"} else {"unloaded"}},"model":{"contextTokens":if loaded {8192} else {0}}}}]}))}
            })).route("/v1/chat/completions",post(move |Json(request):Json<Value>| {
                let wait=wait.lock().unwrap().take().unwrap();
                loaded.store(true,Ordering::Release);
                async move {
                    assert_eq!(request["return_progress"],true);
                    assert!(request["messages"].as_array().unwrap().iter().all(|message|message["role"]!="prompt_read"));
                    let first=format!("data: {}\n\n",json!({"choices":[{"delta":{"role":"assistant","content":null},"finish_reason":null}],"prompt_progress":{"total":100,"cache":20,"processed":30}}));
                    let stream=futures_util::stream::once(async move{Ok::<_,std::io::Error>(first)}).chain(futures_util::stream::once(async move {
                        wait.await.unwrap();
                        Ok::<_,std::io::Error>(format!("data: {}\n\ndata: [DONE]\n\n",json!({"choices":[{"delta":{"content":"Done."},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":2}})))
                    }));
                    axum::response::Response::builder().header("content-type","text/event-stream").body(axum::body::Body::from_stream(stream)).unwrap()
                }
            }))).await.unwrap();
        });
        let directory=std::env::temp_dir().join(format!("hstudio-progress-stream-{}",Uuid::new_v4()));
        let manager=Arc::new(AgentManager::new(&directory).unwrap());
        let session=manager.create(String::new(),"test".into()).unwrap();
        manager.update(&session.id,|session|session.messages.push(AgentMessage::text("user","Hello".into()))).unwrap();
        let worker=manager.clone();let id=session.id.clone();let(_tx,cancel)=watch::channel(false);
        let task=tokio::spawn(async move {worker.run(None,&id,"run",AgentTarget::internal(endpoint,"test".into(),0),cancel).await});
        tokio::time::timeout(Duration::from_secs(5),async {
            loop {
                let saved=manager.get(&session.id).unwrap();
                if let Some(progress)=saved.messages.iter().find_map(|message|message.prompt_progress.as_ref()) {
                    assert_eq!(progress.status,"reading");assert_eq!(progress.processed,30);assert_eq!(saved.usage.requests,0);break;
                }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5),task).await.unwrap().unwrap().unwrap();
        let saved=manager.get(&session.id).unwrap();
        assert_eq!(saved.messages.last().unwrap().content,"Done.");
        assert_eq!(saved.messages.iter().find_map(|message|message.prompt_progress.as_ref()).unwrap().status,"completed");
        assert_eq!(saved.usage.prompt_tokens,100);assert_eq!(saved.usage.completion_tokens,2);assert_eq!(saved.usage.requests,1);
        assert!(manager.request_messages(&saved).iter().all(|message|message["role"]!="prompt_read"));
        server.abort();let _=server.await;drop(manager);let _=std::fs::remove_dir_all(directory);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
    async fn real_auto_chat_reads_prompt_and_records_the_actual_context() {
        let model=PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL is required")).canonicalize().unwrap();
        let resources=std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from).unwrap_or_else(||PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
        let directory=std::env::temp_dir().join(format!("hstudio-real-prompt-{}",Uuid::new_v4()));
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let port=listener.local_addr().unwrap().port();drop(listener);
        let settings=crate::settings::Settings {
            api_port:port,context_size:crate::settings::AUTO_CONTEXT,gpu_layers:"auto".into(),device:std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_else(|_|"none".into()),max_loaded_models:1,
            model_profiles:vec![crate::settings::ModelProfile {id:"auto".into(),api_alias:"auto".into(),model_path:model.to_string_lossy().into_owned(),..Default::default()}],..Default::default()
        };
        std::fs::create_dir_all(&directory).unwrap();crate::settings::save(&directory.join("settings.json"),&settings).unwrap();
        struct Cleanup {core:crate::CoreState,path:PathBuf}
        impl Drop for Cleanup {fn drop(&mut self){let _=self.core.stop_runner();let _=std::fs::remove_dir_all(&self.path);}}
        let fixture=Cleanup{core:crate::CoreState::new(directory.clone(),resources).unwrap(),path:directory.clone()};
        fixture.core.start_runner().unwrap();let endpoint=fixture.core.endpoint().unwrap();
        let client=reqwest::Client::builder().no_proxy().build().unwrap();
        tokio::time::timeout(Duration::from_secs(30),async {
            loop {if client.get(format!("{endpoint}/health")).send().await.is_ok_and(|response|response.status().is_success()){break;}tokio::time::sleep(Duration::from_millis(50)).await;}
        }).await.unwrap();
        let manager=Arc::new(AgentManager::new(&directory).unwrap());
        let session=manager.create(String::new(),"auto".into()).unwrap();
        let config=AgentConfig{project_files:false,edit_files:false,shell:false,internet:false,skills:false,integrations:false,..Default::default()};
        manager.configure(&session.id,"auto".into(),config).unwrap();
        manager.update(&session.id,|session|session.messages.push(AgentMessage::text("user","Say hello in one short sentence.".into()))).unwrap();
        let(_tx,cancel)=watch::channel(false);
        tokio::time::timeout(Duration::from_secs(120),manager.run(None,&session.id,"run",AgentTarget::internal(endpoint.clone(),"auto".into(),0),cancel)).await.unwrap().unwrap();
        let saved=manager.get(&session.id).unwrap();
        assert!(!saved.messages.last().unwrap().content.trim().is_empty());
        assert!(saved.messages.iter().any(|message|message.prompt_progress.as_ref().is_some_and(|progress|progress.status=="completed")));
        let catalog:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        let actual=catalog["data"][0]["h_studio"]["model"]["contextTokens"].as_u64().unwrap();
        assert!(actual>=512);assert_eq!(saved.usage.context_limit_tokens,Some(actual as u32));
        assert!(manager.request_messages(&saved).iter().all(|message|message["role"]!="prompt_read"));
        assert!(saved.usage.last_usage_reported);assert_eq!(saved.usage.requests,1);
        eprintln!("Real hChat Auto: context={actual}, prompt read complete, {} input / {} output",saved.usage.prompt_tokens,saved.usage.completion_tokens);
        manager.update(&session.id,|session|session.messages.push(AgentMessage::text("user","Say hello once more, briefly.".into()))).unwrap();
        let(_tx,cancel)=watch::channel(false);
        tokio::time::timeout(Duration::from_secs(120),manager.run(None,&session.id,"run-two",AgentTarget::internal(endpoint,"auto".into(),0),cancel)).await.unwrap().unwrap();
        let warm=manager.get(&session.id).unwrap();
        let progress=warm.messages.iter().filter_map(|message|message.prompt_progress.as_ref()).next_back().unwrap();
        assert_eq!(progress.status,"completed");assert_eq!(progress.processed,progress.total);
        assert_eq!(warm.usage.context_limit_tokens,Some(actual as u32));assert_eq!(warm.usage.requests,2);
        eprintln!("Real hChat warm prompt: {} cached of {} total; no double-counting",progress.cached,progress.total);
    }
    #[test]
    fn markers_precede_answers_are_token_free_and_do_not_regress() {
        let directory=std::env::temp_dir().join(format!("hstudio-progress-{}",Uuid::new_v4()));
        let manager=AgentManager::new(&directory).unwrap();
        let session=manager.create(String::new(),"test".into()).unwrap();
        let assistant=AgentMessage::text("assistant","Answer".into());let message_id=assistant.id.clone();
        manager.update(&session.id,|session|{session.messages.push(AgentMessage::text("user","Hello".into()));session.messages.push(assistant);}).unwrap();
        let before=manager.request_messages(&manager.get(&session.id).unwrap());
        manager.prompt_progress(&session.id,&message_id,&json!({"prompt_progress":{"total":100,"cache":20,"processed":30}}),None,"run").unwrap();
        let saved=manager.get(&session.id).unwrap();assert_eq!(saved.messages[1].role,"prompt_read");assert_eq!(saved.messages[2].id,message_id);
        assert_eq!(manager.request_messages(&saved),before);
        manager.prompt_read_complete(&session.id,&message_id,None,"run").unwrap();
        manager.prompt_progress(&session.id,&message_id,&json!({"prompt_progress":{"total":100,"cache":0,"processed":1}}),None,"run").unwrap();
        assert_eq!(manager.get(&session.id).unwrap().messages[1].prompt_progress.as_ref().unwrap().status,"completed");
        drop(manager);let _=std::fs::remove_dir_all(directory);
    }
    #[tokio::test]
    async fn an_unterminated_final_sse_event_preserves_prompt_telemetry_and_answer() {
        use axum::{routing::post, Router};
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {
            axum::serve(listener,Router::new().route("/v1/chat/completions",post(||async {
                // EOF can terminate a valid SSE event even without a blank line.
                let event=json!({"choices":[{"delta":{"content":"Done."},"finish_reason":"stop"}],
                    "prompt_progress":{"total":100,"cache":90,"processed":100},
                    "usage":{"prompt_tokens":100,"completion_tokens":2}});
                axum::response::Response::builder().header("content-type","text/event-stream")
                    .body(axum::body::Body::from(format!("data: {event}"))).unwrap()
            }))).await.unwrap();
        });
        let directory=std::env::temp_dir().join(format!("hstudio-progress-tail-{}",Uuid::new_v4()));
        let manager=Arc::new(AgentManager::new(&directory).unwrap());
        let session=manager.create(String::new(),"test".into()).unwrap();
        manager.update(&session.id,|session|session.messages.push(AgentMessage::text("user","Hello".into()))).unwrap();
        let(_tx,cancel)=watch::channel(false);
        manager.run(None,&session.id,"run",AgentTarget::internal(endpoint,"test".into(),8192),cancel).await.unwrap();
        let saved=manager.get(&session.id).unwrap();
        let progress=saved.messages.iter().find_map(|message|message.prompt_progress.as_ref()).unwrap();
        assert_eq!(progress.status,"completed");assert_eq!(progress.processed,100);assert_eq!(progress.cached,90);
        assert_eq!(saved.messages.last().unwrap().content,"Done.");assert_eq!(saved.usage.prompt_tokens,100);
        server.abort();drop(manager);let _=std::fs::remove_dir_all(directory);
    }
    #[tokio::test]
    async fn remote_hstudio_allocation_refreshes_between_turns_and_preserves_a_smaller_manual_cap() {
        use axum::{routing::{get,post}, Router, Json};
        use std::sync::atomic::{AtomicU32,Ordering};
        let allocation=Arc::new(AtomicU32::new(4096));let live=allocation.clone();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {
            let router=Router::new()
                .route("/v1/models",get(move ||{let live=live.clone();async move {
                    Json(json!({"data":[{"id":"test","h_studio":{"schema_version":1,"runtime":{"state":"loaded"},"model":{"contextTokens":live.load(Ordering::Relaxed)}}}]}))
                }}))
                .route("/v1/chat/completions",post(||async {
                    Json(json!({"choices":[{"message":{"content":"Done."},"finish_reason":"stop"}],"usage":{"prompt_tokens":50,"completion_tokens":2}}))
                }));
            axum::serve(listener,router).await.unwrap();
        });
        let directory=std::env::temp_dir().join(format!("hstudio-remote-context-{}",Uuid::new_v4()));
        let manager=Arc::new(AgentManager::new(&directory).unwrap());
        let session=manager.create(String::new(),"test".into()).unwrap();
        manager.configure(&session.id,"test".into(),AgentConfig{project_files:false,edit_files:false,shell:false,internet:false,skills:false,integrations:false,..Default::default()}).unwrap();
        for (actual,manual,expected) in [(4096,None,4096),(2048,None,2048),(4096,Some(1024),1024),(2048,Some(8192),2048)] {
            allocation.store(actual,Ordering::Relaxed);
            let mut target=AgentTarget::internal(endpoint.clone(),"test".into(),8192);
            target.external_model_id=Some("remote".into());target.endpoint=format!("{endpoint}/v1");target.context_limit_override=manual;
            manager.update(&session.id,|session|session.messages.push(AgentMessage::text("user","Hello".into()))).unwrap();
            let(_tx,cancel)=watch::channel(false);
            manager.run(None,&session.id,"run",target,cancel).await.unwrap();
            assert_eq!(manager.get(&session.id).unwrap().usage.context_limit_tokens,Some(expected));
        }
        server.abort();drop(manager);let _=std::fs::remove_dir_all(directory);
    }
}
