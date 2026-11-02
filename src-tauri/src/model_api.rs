//! Public model descriptions are built from profile settings and GGUF headers,
//! never from tensor loading or a request to a model child.
use crate::{gguf, library, settings::Settings};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, Method, Response, StatusCode},
    routing::any,
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::TcpListener,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderIdentity>,
    pub context_tokens: Option<u32>,
    pub model_context_tokens: Option<u64>,
    pub capabilities: gguf::ModelCapabilities,
    pub defaults: gguf::ModelDefaults,
    pub architecture: Option<String>,
    pub quantization: Option<String>,
    pub parameter_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderIdentity {
    pub id: String,
    pub protocol_version: u32,
    pub features: Vec<String>,
}
impl ProviderIdentity {
    pub fn hstudio() -> Self {
        Self {
            id: "h-studio".into(),
            protocol_version: 1,
            features: vec!["model-load-status".into(), "input-tokens".into()],
        }
    }
    pub fn supports(&self, feature: &str) -> bool {
        self.id == "h-studio"
            && self.protocol_version == 1
            && self.features.iter().any(|value| value == feature)
    }
}

pub fn catalog(settings: &Settings) -> Value {
    let data: Vec<_> = settings.effective_profiles().iter().filter(|p| p.enabled).map(|p| {
        let metadata = gguf::read(std::path::Path::new(&p.model_path)).ok();
        let mut details = ModelDetails {
            context_tokens: library::profile_context_size(p, settings.context_size, metadata.as_ref().and_then(|m| m.context_length)),
            ..Default::default()
        };
        let mut meta = json!({});
        if let Some(m) = metadata {
            details.model_context_tokens = m.context_length.filter(|n| *n > 0);
            details.capabilities = m.capabilities;
            details.defaults = m.model_defaults;
            details.architecture = m.architecture;
            details.quantization = m.quantization;
            details.parameter_count = m.parameter_count;
            if let Some(n) = m.memory_metadata.embedding_length { meta["n_embd"] = json!(n); }
        }
        let d = &mut details.defaults;
        if p.temperature.is_some() || p.top_p.is_some() || p.top_k.is_some() || p.min_p.is_some() || p.repeat_penalty.is_some() { d.source = "profile".into(); }
        d.temperature = p.temperature.or(d.temperature);
        d.top_p = p.top_p.or(d.top_p);
        d.top_k = p.top_k.map(u64::from).or(d.top_k);
        d.min_p = p.min_p.or(d.min_p);
        d.repeat_penalty = p.repeat_penalty.or(d.repeat_penalty);
        if let Some(effort) = p.reasoning_effort.as_ref().filter(|effort| details.capabilities.reasoning_effort_levels.as_ref().is_some_and(|levels| levels.contains(effort))) {
            details.capabilities.reasoning_effort_default = Some(effort.clone());
        }
        if let Some(n) = details.model_context_tokens { meta["n_ctx_train"] = json!(n); }
        if let Some(n) = details.context_tokens { meta["n_ctx"] = json!(n); }
        if let Some(n) = details.parameter_count { meta["n_params"] = json!(n); }
        if let Some(architecture) = &details.architecture { meta["architecture"] = json!(architecture); }
        let mut entry = json!({"id":p.api_alias,"object":"model","created":chrono::Utc::now().timestamp(),"owned_by":"h-studio","name":if p.name.is_empty() { &p.api_alias } else { &p.name },
            "meta":meta,"h_studio":{"schema_version":1,"provider":ProviderIdentity::hstudio(),"model":details}});
        if let Some(n) = details.context_tokens { entry["context_length"] = json!(n); }
        if let Some(levels) = &details.capabilities.reasoning_effort_levels { entry["reasoning_effort_levels"] = json!(levels); }
        if let Some(default) = &details.capabilities.reasoning_effort_default { entry["reasoning_effort_default"] = json!(default); }
        let mut capabilities = json!({});
        for (key,value) in [("reasoning", details.capabilities.reasoning), ("tool_calls", details.capabilities.tool_calls),
            ("thinking_toggle", details.capabilities.thinking_toggle), ("reasoning_effort", details.capabilities.reasoning_effort)] {
            if let Some(value) = value { capabilities[key] = json!(value); }
        }
        entry["capabilities"] = capabilities;
        entry
    }).collect();
    json!({"object":"list","data":data})
}

/// Owns the public loopback port for exactly the managed runner's lifetime.
/// The engine remains on a private loopback port; streaming is never buffered.
#[derive(Clone)]
pub struct ApiServer {
    _lifetime: Arc<ApiLifetime>,
    route: Arc<std::sync::RwLock<Arc<GatewayRoute>>>,
    admission: Arc<Mutex<Admission>>,
}
struct ApiLifetime {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
#[derive(Clone)]
struct Gateway {
    route: Arc<std::sync::RwLock<Arc<GatewayRoute>>>,
    client: reqwest::Client,
    admission: Arc<Mutex<Admission>>,
}
#[derive(Default)]
struct Admission {
    updating: bool,
    active: BTreeMap<String, usize>,
}
/// Kept until the response body is consumed or dropped, including SSE streams.
struct RequestAdmission {
    admission: Arc<Mutex<Admission>>,
    alias: String,
}
impl Drop for RequestAdmission {
    fn drop(&mut self) {
        if let Ok(mut admission) = self.admission.lock() {
            if let Some(count) = admission.active.get_mut(&self.alias) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    admission.active.remove(&self.alias);
                }
            }
        }
    }
}
pub struct CatalogUpdateGuard {
    admission: Arc<Mutex<Admission>>,
    affected: BTreeSet<String>,
}
impl Drop for CatalogUpdateGuard {
    fn drop(&mut self) {
        if let Ok(mut admission) = self.admission.lock() {
            admission.updating = false;
        }
    }
}
fn admit(admission: &Arc<Mutex<Admission>>, alias: String) -> Result<RequestAdmission, String> {
    let mut state = admission
        .lock()
        .map_err(|_| "Provider request activity unavailable")?;
    if state.updating {
        return Err("Model profiles are being updated. Retry the request shortly.".into());
    }
    *state.active.entry(alias.clone()).or_default() += 1;
    Ok(RequestAdmission {
        admission: admission.clone(),
        alias,
    })
}
struct GatewayRoute {
    backend: String,
    catalog: Arc<Value>,
}
impl ApiServer {
    pub fn begin_update(&self, affected: &BTreeSet<String>) -> Result<CatalogUpdateGuard, String> {
        let mut state = self
            .admission
            .lock()
            .map_err(|_| "Provider request activity unavailable")?;
        if state.updating {
            return Err("Model profiles are already being updated".into());
        }
        if !affected.is_empty()
            && state
                .active
                .keys()
                .any(|alias| alias == "*" || affected.contains(alias))
        {
            return Err("Wait for the affected model's current requests to finish before changing its profile".into());
        }
        state.updating = true;
        Ok(CatalogUpdateGuard {
            admission: self.admission.clone(),
            affected: affected.clone(),
        })
    }
    pub(crate) fn verify_update_guard(
        &self,
        guard: &CatalogUpdateGuard,
        affected: &BTreeSet<String>,
    ) -> Result<(), String> {
        if !Arc::ptr_eq(&self.admission, &guard.admission) || !affected.is_subset(&guard.affected) {
            return Err(
                "The catalog update does not own the required provider admission guard".into(),
            );
        }
        if !self
            .admission
            .lock()
            .map_err(|_| "Provider request activity unavailable")?
            .updating
        {
            return Err("The provider admission guard is no longer active".into());
        }
        Ok(())
    }
    pub fn activity_snapshot(&self) -> Value {
        match self.admission.lock() {
            Ok(state) => {
                json!({"busyAliases":state.active.keys().filter(|alias| alias.as_str() != "*").collect::<Vec<_>>(),
                "transitioningAliases":[], "activeRequests":state.active.values().sum::<usize>(),
                "catalogUpdating":state.updating,"unknownActivity":state.active.contains_key("*")})
            }
            Err(_) => {
                json!({"busyAliases":[],"transitioningAliases":[],"activeRequests":0,"catalogUpdating":true,"unknownActivity":true})
            }
        }
    }
    pub fn backend(&self) -> Result<String, String> {
        self.route
            .read()
            .map(|route| route.backend.clone())
            .map_err(|_| "Provider API routing unavailable".into())
    }
    pub fn start_empty(listener: TcpListener) -> Result<Self, String> {
        Self::start(listener, String::new(), json!({"object":"list","data":[]}))
    }
    pub fn configure(&self, backend: String, catalog: Value) -> Result<(), String> {
        *self
            .route
            .write()
            .map_err(|_| "Provider API routing unavailable")? = Arc::new(GatewayRoute {
            backend,
            catalog: Arc::new(catalog),
        });
        Ok(())
    }
    pub fn start(listener: TcpListener, backend: String, catalog: Value) -> Result<Self, String> {
        let route = Arc::new(std::sync::RwLock::new(Arc::new(GatewayRoute {
            backend,
            catalog: Arc::new(catalog),
        })));
        let serving_route = route.clone();
        let admission = Arc::new(Mutex::new(Admission::default()));
        let serving_admission = admission.clone();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|e| e.to_string())?;
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("runner-api".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    let app = Router::new().fallback(any(proxy)).with_state(Gateway {
                        route: serving_route,
                        client,
                        admission: serving_admission,
                    });
                    tokio::select! { _ = axum::serve(listener, app) => {}, _ = stopped => {} }
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _lifetime: Arc::new(ApiLifetime {
                stop: Some(stop),
                thread: Some(thread),
            }),
            route,
            admission,
        })
    }
}
impl Drop for ApiLifetime {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn error(status: StatusCode, message: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"error":{"message":message,"type":"server_error"}}).to_string(),
        ))
        .unwrap()
}
async fn proxy(State(state): State<Gateway>, request: Request) -> Response<Body> {
    if request.headers().contains_key(header::ORIGIN) {
        return error(StatusCode::FORBIDDEN, "Browser origins are not allowed");
    }
    // Management belongs to the owner process, never a harness connected to
    // the public loopback endpoint. Reject query-triggered reloads as well.
    if !public_route(
        request.method(),
        request.uri().path(),
        request.uri().query(),
    ) {
        return error(
            StatusCode::FORBIDDEN,
            "Provider management endpoints are private",
        );
    }
    let route = match state.route.read() {
        Ok(route) => route.clone(),
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Provider API routing unavailable",
            )
        }
    };
    if request.method() == Method::GET && request.uri().path() == "/v1/models" {
        let mut response =
            axum::response::IntoResponse::into_response(Json(live_catalog(&state, &route).await));
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
        return response;
    }
    if route.backend.is_empty() {
        if request.method() == Method::GET {
            let value = match request.uri().path() {
                "/health" | "/v1/health" => Some(json!({"status":"ok"})),
                "/models" => Some(json!({"object":"list","data":[]})),
                "/slots" => Some(json!([])),
                "/props" => Some(json!({})),
                _ => None,
            };
            if let Some(value) = value {
                return axum::response::IntoResponse::into_response(Json(value));
            }
        }
        return Response::builder().status(StatusCode::NOT_FOUND).header(header::CONTENT_TYPE,"application/json")
            .body(Body::from(json!({"error":{"message":"No model profiles are exposed. Expose a profile in Models before requesting inference.","type":"invalid_request_error","code":"model_not_found"}}).to_string())).unwrap();
    }
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/")
        .to_owned();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or_default().to_owned();
    let mut headers = request.headers().clone();
    for name in [
        header::HOST,
        header::CONNECTION,
        header::TRANSFER_ENCODING,
        header::CONTENT_LENGTH,
        header::AUTHORIZATION,
    ] {
        headers.remove(name);
    }
    let body = match tokio::time::timeout(
        Duration::from_secs(30),
        to_bytes(request.into_body(), 16 * 1024 * 1024),
    )
    .await
    {
        Ok(Ok(body)) => body,
        _ => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request exceeds the body limit or timed out",
            )
        }
    };
    let request_admission = if model_affecting(&method, &path, &query) {
        let alias = request_alias(&body, &query);
        match admit(&state.admission, alias) {
            Ok(guard) => Some(guard),
            Err(message) => {
                let mut response = error(StatusCode::SERVICE_UNAVAILABLE, &message);
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
                return response;
            }
        }
    } else {
        None
    };
    // Admission and catalog commit share the same exclusion. A slow upload
    // must not keep an old backend snapshot across a completed update.
    let route = match state.route.read() {
        Ok(route) => route.clone(),
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Provider API routing unavailable",
            )
        }
    };
    if route.backend.is_empty() {
        return error(StatusCode::NOT_FOUND, "No model profiles are exposed. Expose a profile in Models before requesting inference.");
    }
    let target = format!("{}{path_and_query}", route.backend);
    match state
        .client
        .request(method, target)
        .headers(headers)
        .body(body)
        .send()
        .await
    {
        Ok(upstream) => {
            let mut response = Response::builder().status(upstream.status());
            for (name, value) in upstream.headers() {
                if !matches!(
                    name.as_str(),
                    "connection" | "transfer-encoding" | "content-length"
                ) {
                    response = response.header(name, value);
                }
            }
            let stream = futures_util::stream::unfold(
                (Box::pin(upstream.bytes_stream()), request_admission),
                |(mut stream, guard)| async move {
                    stream.next().await.map(|chunk| (chunk, (stream, guard)))
                },
            );
            response.body(Body::from_stream(stream)).unwrap()
        }
        Err(_) => error(StatusCode::BAD_GATEWAY, "Local provider unavailable"),
    }
}

fn public_route(method: &Method, path: &str, query: Option<&str>) -> bool {
    // These paths need no encoded segments; using an allow list also prevents
    // a normalized or percent-encoded path from reaching a control endpoint.
    if path.contains('%') || path.split('/').any(|part| matches!(part, "." | "..")) {
        return false;
    }
    if method == Method::GET {
        if path == "/models"
            && url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
                .any(|(key, _)| key == "reload")
        {
            return false;
        }
        return [
            "/v1/models",
            "/models",
            "/health",
            "/v1/health",
            "/props",
            "/metrics",
            "/slots",
            "/lora-adapters",
            "/v1/stream",
        ]
        .contains(&path);
    }
    if method == Method::DELETE {
        return path == "/v1/stream";
    }
    method == Method::POST
        && [
            "/v1/chat/completions",
            "/v1/chat/completions/input_tokens",
            "/v1/completions",
            "/v1/embeddings",
            "/v1/rerank",
            "/completion",
            "/completions",
            "/chat/completions",
            "/embedding",
            "/embeddings",
            "/rerank",
            "/reranking",
            "/v1/reranking",
            "/infill",
            "/tokenize",
            "/detokenize",
            "/apply-template",
            "/v1/chat/completions/control",
            "/v1/responses",
            "/responses",
            "/v1/audio/transcriptions",
            "/audio/transcriptions",
            "/tts",
            "/v1/messages",
            "/v1/systemone",
            "/chat/completions/input_tokens",
            "/responses/input_tokens",
            "/v1/responses/input_tokens",
            "/v1/messages/count_tokens",
            "/v1/streams/lookup",
        ]
        .contains(&path)
}
fn model_affecting(method: &Method, path: &str, query: &str) -> bool {
    if method != Method::GET {
        return true;
    }
    if ["/v1/models", "/models", "/health", "/v1/health"].contains(&path) {
        return false;
    }
    // Telemetry must not make an idle model look busy. Slots remain admitted
    // because the pinned engine handles them as model tasks that can wake it.
    if ["/props", "/metrics", "/lora-adapters"].contains(&path) {
        let values: Vec<_> = url::form_urlencoded::parse(query.as_bytes())
            .filter(|(key, _)| key == "autoload")
            .collect();
        if values.len() == 1 && values[0].1 == "false" {
            return false;
        }
    }
    true
}
fn request_alias(body: &[u8], query: &str) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get("model").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == "model")
                .map(|(_, value)| value.into_owned())
        })
        .filter(|alias| !alias.is_empty())
        .unwrap_or_else(|| "*".into())
}

/// Read-only router status; never expose process arguments, paths or controls.
async fn live_catalog(state: &Gateway, route: &GatewayRoute) -> Value {
    let mut catalog = route.catalog.as_ref().clone();
    if !catalog["data"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            row.pointer("/h_studio/provider/features")
                .and_then(Value::as_array)
                .is_some_and(|features| {
                    features
                        .iter()
                        .any(|feature| feature == "model-load-status")
                })
        })
    }) {
        return catalog;
    }
    let result = tokio::time::timeout(Duration::from_secs(2), async {
        let mut response = state
            .client
            .get(format!("{}/models", route.backend))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice::<Value>(&bytes).ok()
    })
    .await
    .ok()
    .flatten();
    if let (Some(entries), Some(upstream)) = (
        catalog["data"].as_array_mut(),
        result
            .as_ref()
            .and_then(|v| v.get("data").or_else(|| v.get("models")))
            .and_then(Value::as_array),
    ) {
        for entry in entries {
            if let Some(model) = upstream.iter().find(|model| model["id"] == entry["id"]) {
                if let Some(status) = model
                    .pointer("/status/value")
                    .and_then(Value::as_str)
                    .filter(|value| {
                        ["loaded", "loading", "unloaded", "sleeping", "unloading"].contains(value)
                    })
                {
                    entry["h_studio"]["runtime"] = json!({"state":status});
                }
            }
        }
    }
    catalog
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    #[tokio::test]
    async fn empty_provider_supports_native_and_openai_health_paths() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = ApiServer::start_empty(listener).unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for path in ["/health", "/v1/health"] {
            let response = client
                .get(format!("{endpoint}{path}"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.json::<Value>().await.unwrap()["status"], "ok");
        }
        drop(server);
    }
    #[test]
    fn updates_block_affected_requests_and_wildcards_but_preserve_other_streams() {
        let server = ApiServer::start_empty(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let stream = admit(&server.admission, "a".into()).unwrap();
        assert!(server.begin_update(&BTreeSet::from(["a".into()])).is_err());
        let update = server.begin_update(&BTreeSet::from(["b".into()])).unwrap();
        assert!(server
            .verify_update_guard(&update, &BTreeSet::from(["b".into()]))
            .is_ok());
        assert!(server
            .verify_update_guard(&update, &BTreeSet::from(["a".into()]))
            .is_err());
        let other = ApiServer::start_empty(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        assert!(other
            .verify_update_guard(&update, &BTreeSet::new())
            .is_err());
        assert!(admit(&server.admission, "b".into()).is_err());
        assert_eq!(server.activity_snapshot()["activeRequests"], 1);
        drop(update);
        drop(stream);
        let wildcard = admit(&server.admission, "*".into()).unwrap();
        assert!(server.begin_update(&BTreeSet::from(["b".into()])).is_err());
        drop(wildcard);
        assert!(server.begin_update(&BTreeSet::from(["b".into()])).is_ok());
    }
    #[test]
    fn harness_cannot_reach_model_management_or_encoded_paths() {
        for (method, path, query) in [
            (Method::POST, "/models/load", None),
            (Method::POST, "/models/unload", None),
            (Method::DELETE, "/models", None),
            (Method::POST, "/models", None),
            (Method::GET, "/models", Some("reload=1")),
            (Method::GET, "/models", Some("%72eload=1")),
            (Method::POST, "/v1/../models/load", None),
            (Method::POST, "/v1/%2e%2e/models/load", None),
            (Method::POST, "/props", None),
        ] {
            assert!(!public_route(&method, path, query), "{method} {path}");
        }
        assert!(public_route(&Method::GET, "/models", None));
        assert!(public_route(&Method::POST, "/v1/chat/completions", None));
        assert_eq!(
            request_alias(br#"{"model":"coder"}"#, "model=other"),
            "coder"
        );
        assert_eq!(request_alias(b"", "model=alias%2Done"), "alias-one");
        assert_eq!(request_alias(b"{}", ""), "*");
        assert!(!model_affecting(
            &Method::GET,
            "/metrics",
            "model=a&autoload=false"
        ));
        assert!(model_affecting(
            &Method::GET,
            "/metrics",
            "model=a&autoload=true&autoload=false"
        ));
        assert!(model_affecting(&Method::GET, "/metrics", "model=a"));
        assert!(model_affecting(
            &Method::GET,
            "/slots",
            "model=a&autoload=false"
        ));
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn admission_lives_until_stream_completion_and_unrelated_updates_do_not_cancel_it() {
        use axum::routing::post;
        let finish = Arc::new(tokio::sync::Notify::new());
        let released = finish.clone();
        let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", backend_listener.local_addr().unwrap());
        let backend_task = tokio::spawn(async move {
            let app = Router::new().route(
                "/v1/chat/completions",
                post(move || {
                    let released = released.clone();
                    async move {
                        let stream = futures_util::stream::unfold(
                            (0, released),
                            |(step, released)| async move {
                                match step {
                                    0 => Some((
                                        Ok::<_, std::io::Error>("data: first\n\n"),
                                        (1, released),
                                    )),
                                    1 => {
                                        released.notified().await;
                                        Some((Ok("data: [DONE]\n\n"), (2, released)))
                                    }
                                    _ => None,
                                }
                            },
                        );
                        Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }),
            );
            axum::serve(backend_listener, app).await.unwrap();
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = ApiServer::start(listener, backend, json!({"data":[]})).unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut response = client
            .post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":"a","stream":true}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response
            .chunk()
            .await
            .unwrap()
            .unwrap()
            .starts_with(b"data: first"));
        assert_eq!(server.activity_snapshot()["activeRequests"], 1);
        assert!(server.begin_update(&BTreeSet::from(["a".into()])).is_err());
        let update = server.begin_update(&BTreeSet::from(["b".into()])).unwrap();
        let refused = client
            .post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":"b"}))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.headers().get(header::RETRY_AFTER).unwrap(), "1");
        finish.notify_one();
        assert!(response.text().await.unwrap().contains("[DONE]"));
        drop(update);
        tokio::time::timeout(Duration::from_secs(2), async {
            while server.activity_snapshot()["activeRequests"] != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(server.begin_update(&BTreeSet::from(["a".into()])).is_ok());
        drop(server);
        backend_task.abort();
    }
}
