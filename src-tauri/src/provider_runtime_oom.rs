//! An allocator error is evidence of runtime pressure. Admission budgets are
//! planning inputs and cannot interrupt inference after a model is resident.
use super::*;

pub(super) const RECOVERING: &str =
    "The provider is releasing model memory after an allocation failure. Retry shortly.";
const OOM_MESSAGE: &str = "The model could not allocate enough memory. Use a smaller model, reduce context or GPU layers, or close other applications.";

pub(super) struct RecoveryState {
    id: u64,
    aliases: Option<BTreeSet<String>>,
}

impl Admission {
    pub(super) fn recovering_model(&self, alias: &str) -> bool {
        self.oom_recovery.as_ref().is_some_and(|recovery| {
            recovery.aliases.as_ref().is_none_or(|aliases| {
                aliases.contains(alias) || alias == "*" && !aliases.is_empty()
            })
        })
    }
}

struct Recovery {
    state: Gateway,
    backend: String,
    backend_epoch: u64,
    id: u64,
}

impl Drop for Recovery {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.admission.lock() {
            if state
                .oom_recovery
                .as_ref()
                .is_some_and(|recovery| recovery.id == self.id)
            {
                state.oom_recovery = None;
            }
        }
    }
}

impl Recovery {
    fn current(&self) -> bool {
        self.state.route.read().is_ok_and(|route| {
            route.backend_epoch == self.backend_epoch && route.backend == self.backend
        }) && self.state.admission.lock().is_ok_and(|state| {
            state
                .oom_recovery
                .as_ref()
                .is_some_and(|recovery| recovery.id == self.id)
        })
    }

    async fn catalog(&self) -> Result<Value, String> {
        load_admission::get(&self.state.client, &self.backend, "/models").await
    }

    async fn drain(&self) -> Result<(), String> {
        if !self.current() {
            return Ok(());
        }
        let catalog = self.catalog().await?;
        let mut pending: BTreeSet<_> = rows(&catalog)?
            .iter()
            .filter_map(|row| {
                matches!(status(row), Some("loaded" | "sleeping"))
                    .then(|| row["id"].as_str().map(str::to_owned))
                    .flatten()
            })
            .collect();
        {
            let mut state = self
                .state
                .admission
                .lock()
                .map_err(|_| "Provider activity unavailable")?;
            let Some(recovery) = state.oom_recovery.as_mut().filter(|r| r.id == self.id) else {
                return Ok(());
            };
            recovery.aliases = Some(pending.clone());
        }

        while !pending.is_empty() && self.current() {
            let mut completed = Vec::new();
            for alias in &pending {
                if !self.current() {
                    return Ok(());
                }
                let Ok(_action) = load_admission::idle_action(&self.state.admission, alias) else {
                    continue;
                };
                match self.drain_idle(alias).await {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(message) => record_runtime_log(&self.state.runtime_logs,
                        format!("Could not release model {alias} after an allocation failure: {message}")),
                }
                completed.push(alias.clone());
            }
            {
                let mut state = self
                    .state
                    .admission
                    .lock()
                    .map_err(|_| "Provider activity unavailable")?;
                let Some(recovery) = state.oom_recovery.as_mut().filter(|r| r.id == self.id) else {
                    return Ok(());
                };
                for alias in completed {
                    pending.remove(&alias);
                    if let Some(aliases) = recovery.aliases.as_mut() {
                        aliases.remove(&alias);
                    }
                }
            }
            if !pending.is_empty() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(())
    }

    async fn drain_idle(&self, alias: &str) -> Result<bool, String> {
        let catalog = self.catalog().await?;
        let current = rows(&catalog)?
            .iter()
            .find(|row| row["id"] == alias)
            .and_then(status);
        match current {
            Some("loaded") => {
                if load_admission::native_model_busy(&self.state.client, &self.backend, alias)
                    .await?
                {
                    return Ok(false);
                }
            }
            Some("sleeping") => {}
            Some("loading" | "unloading") => return Ok(false),
            _ => return Ok(true),
        }
        if !self.current() {
            return Ok(true);
        }
        load_admission::unload_idle_model(&self.state.client, &self.backend, alias).await?;
        record_runtime_log(
            &self.state.runtime_logs,
            format!("Unloaded {alias} after an inference allocation failure"),
        );
        Ok(true)
    }
}

fn rows(catalog: &Value) -> Result<&Vec<Value>, String> {
    catalog
        .get("data")
        .or_else(|| catalog.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid loaded model catalog".into())
}

fn status(row: &Value) -> Option<&str> {
    row.pointer("/status/value").and_then(Value::as_str)
}

fn start_recovery(state: &Gateway, route: &GatewayRoute) {
    // Read the policy and acquire ownership without yielding. A later Off or
    // backend switch cancels queued actions before any subsequent unload.
    let Ok(active_route) = state.route.read() else {
        return;
    };
    if active_route.backend_epoch != route.backend_epoch || active_route.backend != route.backend {
        return;
    }
    let Ok(policy) = state.load_policy.read() else {
        return;
    };
    if !policy.recovery_enabled() {
        return;
    }
    let Ok(mut admission) = state.admission.lock() else {
        return;
    };
    if admission.oom_recovery.is_some() {
        return;
    }
    admission.oom_generation = admission.oom_generation.wrapping_add(1);
    let id = admission.oom_generation;
    admission.oom_recovery = Some(RecoveryState { id, aliases: None });
    drop(admission);
    drop(policy);
    drop(active_route);
    let recovery = Recovery {
        state: state.clone(),
        backend: route.backend.clone(),
        backend_epoch: route.backend_epoch,
        id,
    };
    tokio::spawn(async move {
        if let Err(message) = recovery.drain().await {
            record_runtime_log(
                &recovery.state.runtime_logs,
                format!("Could not release model memory after an allocation failure: {message}"),
            );
        }
    });
}

pub(super) fn inference(method: &Method, path: &str) -> bool {
    *method == Method::POST
        && matches!(
            path.strip_prefix("/v1").unwrap_or(path),
            "/completion"
                | "/completions"
                | "/chat/completions"
                | "/responses"
                | "/messages"
                | "/embedding"
                | "/embeddings"
                | "/rerank"
                | "/reranking"
                | "/infill"
                | "/audio/transcriptions"
                | "/tts"
                | "/systemone"
        )
}

pub(super) fn event_payload(frame: &[u8], before_output: bool) -> Option<Value> {
    if frame.len() > 64 * 1024
        || !before_output && !frame.windows(7).any(|window| window == b"\"error\"")
    {
        return None;
    }
    let text = std::str::from_utf8(frame).ok()?;
    let payload = text
        .split(['\r', '\n'])
        .filter_map(|line| {
            line.strip_prefix("data:")
                .map(|data| data.strip_prefix(' ').unwrap_or(data))
        })
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&payload).ok()
}

pub(super) fn inference_output(value: &Value) -> bool {
    value["choices"].as_array().is_some_and(|choices| {
        choices.iter().any(|choice| {
            choice["text"].as_str().is_some_and(|text| !text.is_empty())
                || ["content", "reasoning", "reasoning_content", "tool_calls"]
                    .iter()
                    .any(|key| {
                        let delta = &choice["delta"][*key];
                        delta.as_str().is_some_and(|text| !text.is_empty())
                            || delta.as_array().is_some_and(|items| !items.is_empty())
                    })
        })
    }) || value["type"].as_str().is_some_and(|kind| {
        kind == "content_block_delta" || kind.starts_with("response.") && kind.ends_with(".delta")
    })
}

pub(super) fn rewrite_event(frame: Option<&axum::body::Bytes>, error: &Value) -> axum::body::Bytes {
    // Event metadata travels in separate frames. Preserve its dispatch type
    // and the data frame's line endings when replacing the payload.
    let Some(frame) = frame else {
        return axum::body::Bytes::from(format!("event: error\ndata: {error}\n\n"));
    };
    let line_end = if frame.windows(2).any(|value| value == b"\r\n") {
        "\r\n"
    } else if frame.contains(&b'\r') {
        "\r"
    } else {
        "\n"
    };
    axum::body::Bytes::from(format!("data: {error}{line_end}{line_end}"))
}

fn error_path(value: &Value) -> Option<&'static str> {
    if value["error"].is_object() {
        Some("/error")
    } else if value
        .pointer("/response/error")
        .is_some_and(Value::is_object)
    {
        Some("/response/error")
    } else if value["type"] == "error" && value["message"].is_string() {
        Some("")
    } else {
        None
    }
}

async fn matching_log(state: &Gateway, request: &RequestAdmission, require_oom: bool) -> bool {
    let Some(since) = request.forwarded_at else {
        return false;
    };
    if request.alias == "*" {
        return false;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
    loop {
        let logs = state
            .runtime_logs
            .read()
            .ok()
            .and_then(|slot| slot.as_ref().and_then(std::sync::Weak::upgrade));
        let Some(logs) = logs else {
            return false;
        };
        if logs.lock().is_ok_and(|logs| {
            if require_oom {
                crate::runner::failure::runtime_oom(&logs, &request.alias, since)
            } else {
                crate::runner::failure::child_ready(&logs, &request.alias, since)
            }
        }) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub(super) async fn diagnose(
    state: &Gateway,
    route: &GatewayRoute,
    request: &RequestAdmission,
    value: Option<Value>,
    saw_output: bool,
) -> Option<Value> {
    let path = value.as_ref().and_then(error_path);
    let error = value.as_ref().and_then(|value| value.pointer(path?));
    let confirmed = if let Some(error) = error {
        let code = ["type", "code"].into_iter().any(|key| {
            error[key].as_str().is_some_and(|value| {
                matches!(
                    value.to_ascii_lowercase().as_str(),
                    "out_of_memory" | "gpu_out_of_memory" | "memory_allocation_failed" | "oom"
                )
            })
        });
        let message = error["message"].as_str().unwrap_or("");
        code || crate::runner::failure::allocation_failure(message)
            || matches!(
                message.trim(),
                "Compute error." | "decode() failed: Compute error." | "Proxy read error"
            ) && matching_log(state, request, true).await
    } else if value.is_none() {
        matching_log(state, request, true).await
    } else {
        false
    };
    if !confirmed {
        return None;
    }
    let enabled = state
        .load_policy
        .read()
        .is_ok_and(|policy| policy.recovery_enabled());
    if enabled && (request.was_ready || saw_output || matching_log(state, request, false).await) {
        start_recovery(state, route);
    }
    let mut safe = value.unwrap_or_else(|| json!({"error":{}}));
    if path == Some("") {
        // Responses may carry a top-level error event with code and message.
        safe["message"] = json!(OOM_MESSAGE);
        safe["code"] = json!("out_of_memory");
    } else {
        let typed_event = safe["type"] == "error";
        let error = safe.pointer_mut(path.unwrap_or("/error"))?;
        let kind = if typed_event {
            error["type"].as_str().unwrap_or("api_error")
        } else {
            "out_of_memory"
        };
        *error = json!({"message":OOM_MESSAGE,"type":kind,"code":"out_of_memory"});
    }
    Some(safe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixture {
        api: ApiServer,
        endpoint: String,
        client: reqwest::Client,
        finish_busy: Arc<tokio::sync::Notify>,
        unloads: Arc<Mutex<Vec<String>>>,
        requests: Arc<AtomicUsize>,
        native: tokio::task::JoinHandle<()>,
    }

    impl Fixture {
        async fn start(protection: crate::settings::MemoryProtectionMode) -> Self {
            let resident = Arc::new(Mutex::new(BTreeSet::from([
                "failed".to_owned(),
                "busy".to_owned(),
                "idle".to_owned(),
            ])));
            let unloads = Arc::new(Mutex::new(Vec::new()));
            let requests = Arc::new(AtomicUsize::new(0));
            let finish_busy = Arc::new(tokio::sync::Notify::new());
            let native_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", native_listener.local_addr().unwrap());
            let app = Router::new()
                .route("/models", get({
                    let resident = resident.clone();
                    move || {
                        let resident = resident.clone();
                        async move {
                            let resident = resident.lock().unwrap();
                            let data = ["failed", "busy", "idle", "cold"].map(|id| json!({
                                "id": id, "status": {"value": if resident.contains(id) {"loaded"} else {"unloaded"}}
                            }));
                            Json(json!({"data": data}))
                        }
                    }
                }))
                .route("/metrics", get(|| async { "llamacpp:requests_processing 0\nllamacpp:requests_deferred 0\n" }))
                .route("/health", get(|| async { "ok" }))
                .route("/v1/chat/completions/control", post(|| async { Json(json!({"success":true})) }))
                .route("/models/unload", post({
                    let unloads = unloads.clone();
                    move |Json(body): Json<Value>| {
                        let resident = resident.clone();
                        let unloads = unloads.clone();
                        async move {
                            let alias = body["model"].as_str().unwrap();
                            resident.lock().unwrap().remove(alias);
                            unloads.lock().unwrap().push(alias.into());
                            Json(json!({"success": true}))
                        }
                    }
                }))
                .route("/v1/chat/completions", post({
                    let finish_busy = finish_busy.clone();
                    let requests = requests.clone();
                    move |Json(body): Json<Value>| {
                        let finish_busy = finish_busy.clone();
                        let requests = requests.clone();
                        async move {
                            requests.fetch_add(1, Ordering::SeqCst);
                            if (body["model"] == "failed" || body["model"] == "cold") && body["stream"] == false {
                                return Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .header(header::CONTENT_TYPE, "application/json")
                                    .body(Body::from(json!({"error":{"message":"CUDA error: out of memory"}}).to_string()))
                                    .unwrap();
                            }
                            if body["model"] == "loading" {
                                return Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .header(header::CONTENT_TYPE, "application/json")
                                    .body(Body::from(json!({"error":{"message":"model name=loading failed to load"}}).to_string()))
                                    .unwrap();
                            }
                            let busy = body["model"] == "busy";
                            let mode = body["test_error"].as_str().unwrap_or("oom");
                            let tail = if busy {
                                "data: [DONE]\n\n"
                            } else if mode == "device_lost" {
                                "data: {\"error\":{\"message\":\"vk::Queue::submit: ErrorDeviceLost\"}}\n\n"
                            } else if mode == "compute" {
                                "data: {\"error\":{\"message\":\"Compute error.\"}}\n\n"
                            } else {
                                "data: {\"error\":{\"message\":\"decode() failed: vk::Device::allocateMemory: ErrorOutOfDeviceMemory\"}}\n\n"
                            };
                            let stream = futures_util::stream::once(async {
                                Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"out of memory is plain text\"}}]}\n\n")
                            }).chain(futures_util::stream::once(async move {
                                if busy { finish_busy.notified().await; }
                                Ok(tail)
                            }));
                            Response::builder().header(header::CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream)).unwrap()
                        }
                    }
                }));
            let native =
                tokio::spawn(async move { axum::serve(native_listener, app).await.unwrap() });
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let api = ApiServer::start(listener, backend, json!({"data":[]})).unwrap();
            api.set_load_policy(
                &Settings {
                    memory_protection_mode: protection,
                    model_profiles: ["failed", "busy", "idle", "cold"]
                        .map(|alias| crate::settings::ModelProfile {
                            api_alias: alias.into(),
                            ..Default::default()
                        })
                        .to_vec(),
                    ..Settings::default()
                },
                "vulkan",
            );
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            Self {
                api,
                endpoint,
                client,
                finish_busy,
                unloads,
                requests,
                native,
            }
        }

        async fn request(&self, model: &str, stream: bool, error: &str) -> reqwest::Response {
            self.client
                .post(format!("{}/v1/chat/completions", self.endpoint))
                .json(&json!({"model":model,"stream":stream,"test_error":error}))
                .send()
                .await
                .unwrap()
        }

        async fn wait_for_unloads(&self, count: usize) {
            tokio::time::timeout(Duration::from_secs(4), async {
                while self.unloads.lock().unwrap().len() < count {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.native.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_oom_releases_idle_models_then_waits_for_the_busy_stream() {
        let fixture = Fixture::start(crate::settings::MemoryProtectionMode::Balanced).await;
        let mut busy = fixture.request("busy", true, "oom").await;
        assert!(busy.chunk().await.unwrap().unwrap().starts_with(b"data:"));
        let failure = fixture
            .request("failed", true, "oom")
            .await
            .text()
            .await
            .unwrap();
        assert!(failure.contains("out of memory is plain text"));
        assert!(failure.contains("\"type\":\"out_of_memory\""));
        assert!(!failure.contains("ErrorOutOfDeviceMemory"));
        fixture.wait_for_unloads(2).await;
        assert_eq!(*fixture.unloads.lock().unwrap(), ["failed", "idle"]);
        let waiting = fixture.request("busy", true, "oom").await;
        assert_eq!(waiting.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(waiting.text().await.unwrap().contains("allocation failure"));
        assert_eq!(fixture.requests.load(Ordering::SeqCst), 2);
        assert!(fixture
            .client
            .post(format!("{}/v1/chat/completions/control", fixture.endpoint))
            .json(&json!({"model":"busy"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_success());

        fixture.finish_busy.notify_one();
        assert!(busy.text().await.unwrap().contains("[DONE]"));
        fixture.wait_for_unloads(3).await;
        assert_eq!(*fixture.unloads.lock().unwrap(), ["failed", "idle", "busy"]);
        assert!(fixture
            .client
            .get(format!("{}/health", fixture.endpoint))
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn off_reports_a_confirmed_http_oom_without_queued_unloads() {
        let fixture = Fixture::start(crate::settings::MemoryProtectionMode::Off).await;
        let failure = fixture.request("failed", false, "oom").await;
        assert_eq!(failure.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            failure.json::<Value>().await.unwrap()["error"]["type"],
            "out_of_memory"
        );
        assert!(fixture.api.admission.lock().unwrap().oom_recovery.is_none());
        assert!(fixture.unloads.lock().unwrap().is_empty());
        assert_eq!(fixture.requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_typed_cold_load_oom_is_reported_without_draining_residents() {
        let fixture = Fixture::start(crate::settings::MemoryProtectionMode::Balanced).await;
        let failure = fixture.request("cold", false, "oom").await;
        assert_eq!(failure.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            failure.json::<Value>().await.unwrap()["error"]["type"],
            "out_of_memory"
        );
        assert!(fixture.api.admission.lock().unwrap().oom_recovery.is_none());
        assert!(fixture.unloads.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn switching_protection_off_or_replacing_the_backend_cancels_queued_unloads() {
        for replace_backend in [false, true] {
            let fixture = Fixture::start(crate::settings::MemoryProtectionMode::Balanced).await;
            let mut busy = fixture.request("busy", true, "oom").await;
            assert!(busy.chunk().await.unwrap().is_some());
            assert!(fixture
                .request("failed", true, "oom")
                .await
                .text()
                .await
                .unwrap()
                .contains("out_of_memory"));
            fixture.wait_for_unloads(2).await;
            if replace_backend {
                let backend = fixture.api.backend().unwrap();
                fixture
                    .api
                    .configure(String::new(), json!({"data":[]}))
                    .unwrap();
                fixture.api.configure(backend, json!({"data":[]})).unwrap();
            } else {
                fixture.api.set_load_policy(
                    &Settings {
                        memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
                        ..Settings::default()
                    },
                    "vulkan",
                );
            }
            fixture.finish_busy.notify_one();
            assert!(busy.text().await.unwrap().contains("[DONE]"));
            assert!(fixture.api.admission.lock().unwrap().oom_recovery.is_none());
            assert_eq!(*fixture.unloads.lock().unwrap(), ["failed", "idle"]);
        }
    }

    #[test]
    fn error_frame_replacement_keeps_the_original_newlines_and_dialect() {
        let frame = axum::body::Bytes::from_static(b"data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"out_of_memory\"}}}\r\n\r\n");
        let payload = event_payload(&frame, true).unwrap();
        assert_eq!(error_path(&payload), Some("/response/error"));
        let rewritten = rewrite_event(Some(&frame), &payload);
        assert!(rewritten.ends_with(b"\r\n\r\n"));
        assert_eq!(event_payload(&rewritten, true).unwrap(), payload);
        let responses = json!({"type":"error","code":"out_of_memory","message":"memory"});
        assert_eq!(error_path(&responses), Some(""));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn compute_errors_device_loss_and_load_failures_do_not_imply_runtime_oom() {
        let fixture = Fixture::start(crate::settings::MemoryProtectionMode::Balanced).await;
        for kind in ["device_lost", "compute"] {
            let body = fixture
                .request("failed", true, kind)
                .await
                .text()
                .await
                .unwrap();
            assert!(!body.contains("out_of_memory"));
            assert!(body.contains(if kind == "compute" {
                "Compute error."
            } else {
                "ErrorDeviceLost"
            }));
        }
        let startup = fixture
            .request("loading", false, "oom")
            .await
            .text()
            .await
            .unwrap();
        assert!(startup.contains("Model failed to load."));
        assert!(!startup.contains("out_of_memory"));
        assert!(fixture.api.admission.lock().unwrap().oom_recovery.is_none());
        assert!(fixture.unloads.lock().unwrap().is_empty());
    }
}
