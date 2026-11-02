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
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{net::TcpListener, sync::Arc, time::Duration};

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
        Self { id: "h-studio".into(), protocol_version: 1, features: vec!["model-load-status".into(), "input-tokens".into()] }
    }
    pub fn supports(&self, feature: &str) -> bool {
        self.id == "h-studio" && self.protocol_version == 1 && self.features.iter().any(|value| value == feature)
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
}
struct ApiLifetime {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
#[derive(Clone)]
struct Gateway {
    route: Arc<std::sync::RwLock<Arc<GatewayRoute>>>,
    client: reqwest::Client,
}
struct GatewayRoute {
    backend: String,
    catalog: Arc<Value>,
}
impl ApiServer {
    pub fn start_empty(listener: TcpListener) -> Result<Self, String> {
        Self::start(listener, String::new(), json!({"object":"list","data":[]}))
    }
    pub fn configure(&self, backend: String, catalog: Value) -> Result<(), String> {
        *self.route.write().map_err(|_| "Provider API routing unavailable")? = Arc::new(GatewayRoute {backend, catalog:Arc::new(catalog)});
        Ok(())
    }
    pub fn start(listener: TcpListener, backend: String, catalog: Value) -> Result<Self, String> {
        let route = Arc::new(std::sync::RwLock::new(Arc::new(GatewayRoute {backend, catalog:Arc::new(catalog)})));
        let serving_route = route.clone();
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
                    });
                    tokio::select! { _ = axum::serve(listener, app) => {}, _ = stopped => {} }
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _lifetime: Arc::new(ApiLifetime {stop:Some(stop), thread:Some(thread)}),
            route,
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
    let route = match state.route.read() {
        Ok(route) => route.clone(),
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, "Provider API routing unavailable"),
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
                "/health" => Some(json!({"status":"ok"})),
                "/models" => Some(json!({"object":"list","data":[]})),
                "/slots" => Some(json!([])),
                "/props" => Some(json!({})),
                _ => None,
            };
            if let Some(value) = value { return axum::response::IntoResponse::into_response(Json(value)); }
        }
        return Response::builder().status(StatusCode::NOT_FOUND).header(header::CONTENT_TYPE,"application/json")
            .body(Body::from(json!({"error":{"message":"No model profiles are exposed. Expose a profile in Models before requesting inference.","type":"invalid_request_error","code":"model_not_found"}}).to_string())).unwrap();
    }
    let target = format!(
        "{}{}",
        route.backend,
        request
            .uri()
            .path_and_query()
            .map(|v| v.as_str())
            .unwrap_or("/")
    );
    let method = request.method().clone();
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
            response
                .body(Body::from_stream(upstream.bytes_stream()))
                .unwrap()
        }
        Err(_) => error(StatusCode::BAD_GATEWAY, "Local provider unavailable"),
    }
}

/// Read-only router status; never expose process arguments, paths or controls.
async fn live_catalog(state: &Gateway, route: &GatewayRoute) -> Value {
    let mut catalog = route.catalog.as_ref().clone();
    if !catalog["data"].as_array().is_some_and(|rows| rows.iter().any(|row| {
        row.pointer("/h_studio/provider/features").and_then(Value::as_array)
            .is_some_and(|features| features.iter().any(|feature| feature == "model-load-status"))
    })) { return catalog; }
    let result = tokio::time::timeout(Duration::from_secs(2), async {
        let mut response = state.client.get(format!("{}/models", route.backend)).send().await.ok()?;
        if !response.status().is_success() { return None; }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 { return None; }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice::<Value>(&bytes).ok()
    }).await.ok().flatten();
    if let (Some(entries), Some(upstream)) = (catalog["data"].as_array_mut(), result.as_ref().and_then(|v| v.get("data").or_else(|| v.get("models"))).and_then(Value::as_array)) {
        for entry in entries {
            if let Some(model) = upstream.iter().find(|model| model["id"] == entry["id"]) {
                if let Some(status) = model.pointer("/status/value").and_then(Value::as_str).filter(|value| ["loaded", "loading", "unloaded", "sleeping", "unloading"].contains(value)) {
                    entry["h_studio"]["runtime"] = json!({"state":status});
                }
            }
        }
    }
    catalog
}
