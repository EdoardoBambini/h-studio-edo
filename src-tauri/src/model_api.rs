//! Public model descriptions are built from profile settings and GGUF headers,
//! never from tensor loading or a request to a model child.
#[path = "provider_admission.rs"]
mod load_admission;
#[path = "gateway_sse.rs"]
mod gateway_sse;
pub(crate) use load_admission::wait_until_unloaded;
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

/// Bind a specific owned endpoint, preserving immediate Unix restarts.
/// Unix requires reuse on both listeners to restart after server-side TIME_WAIT;
/// Windows deliberately retains std's non-reuse policy to avoid socket takeover.
pub(crate) fn bind_owned_listener(address: std::net::SocketAddr) -> std::io::Result<TcpListener> {
    if address.ip().is_unspecified() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Owned HTTP endpoints require a specific local address"));
    }
    #[cfg(target_os = "macos")]
    if address.port() != 0 {
        // BSD permits a reused specific listener to supersede an existing reused
        // wildcard listener. Refuse reachable listeners first, including these
        // wildcard endpoints; TIME_WAIT has no listener and refuses connections.
        match std::net::TcpStream::connect_timeout(&address, Duration::from_millis(150)) {
            Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "An existing listener already serves this address")),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {}
            Err(error) => return Err(error),
        }
    }
    #[cfg(unix)]
    {
        use socket2::{Domain, Protocol, Socket, Type};
        let domain = if address.is_ipv6() { Domain::IPV6 } else { Domain::IPV4 };
        let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
        socket.set_reuse_address(true)?;
        socket.bind(&address.into())?;
        socket.listen(128)?;
        Ok(socket.into())
    }
    #[cfg(not(unix))]
    {
        TcpListener::bind(address)
    }
}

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
            features: vec!["model-load-status".into(), "input-tokens".into(), "prompt-progress".into(), "token-progress".into()],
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
    runtime_logs: RuntimeLogs,
    load_gate: Arc<tokio::sync::Mutex<()>>,
    load_policy: Arc<std::sync::RwLock<load_admission::Policy>>,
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
    runtime_logs: RuntimeLogs,
    load_gate: Arc<tokio::sync::Mutex<()>>,
    load_policy: Arc<std::sync::RwLock<load_admission::Policy>>,
}
#[derive(Default)]
struct Admission {
    updating: bool,
    active: BTreeMap<String, usize>,
    transitions: BTreeSet<String>,
    waiting_load: BTreeMap<String, usize>,
    last_finished: BTreeMap<String, chrono::DateTime<chrono::Utc>>,
    memory_epoch: u64,
    memory_interruptions: BTreeMap<String, (u64, String, bool)>,
}
/// Kept until the response body is consumed or dropped, including SSE streams.
struct RequestAdmission {
    admission: Arc<Mutex<Admission>>,
    alias: String,
    started: chrono::DateTime<chrono::Utc>,
    forwarded_at: Option<chrono::DateTime<chrono::Utc>>,
    forwarded_epoch: Option<u64>,
    diagnostic_id: String,
}
fn record_finished(state: &mut Admission, alias: &str) {
    if alias == "*" { return; }
    // Invalid external model IDs must not grow an owner's activity ledger
    // forever. This history is advisory, never used to grant permissions.
    if !state.last_finished.contains_key(alias) && state.last_finished.len() >= 1024 {
        if let Some(oldest)=state.last_finished.iter().min_by_key(|(_,time)|*time).map(|(alias,_)|alias.clone()) {
            state.last_finished.remove(&oldest);
        }
    }
    state.last_finished.insert(alias.into(), chrono::Utc::now());
}
impl RequestAdmission {
    fn mark_forwarded(&mut self) -> Result<(),String> {
        let state=self.admission.lock().map_err(|_|"Provider activity unavailable")?;
        if state.transitions.contains(&self.alias) || self.alias == "*" && !state.transitions.is_empty() {
            return Err("Model memory is being released. Retry the request shortly.".into());
        }
        // Shares an ordering point with a protective unload: either this
        // attempt precedes its interruption, or it is not sent into teardown.
        self.forwarded_at=Some(chrono::Utc::now());
        self.forwarded_epoch=Some(state.memory_epoch);
        Ok(())
    }
    fn memory_interruption(&self) -> Option<String> { self.correlated_memory_interruption(false) }
    fn correlated_memory_interruption(&self, failed: bool) -> Option<String> {
        let attempt=self.forwarded_epoch?;let state=self.admission.lock().ok()?;
        if self.alias == "*" {
            // No default model is invented for ambiguous native requests. A
            // healthy stream cannot be cancelled by another child's unload.
            if !failed {return None;}
            state.memory_interruptions.values().filter(|(epoch,_,confirmed)| *epoch>attempt && *confirmed).max_by_key(|(epoch,_,_)|*epoch)
                .map(|_|"The provider released model memory while this request failed. Retry the request, use a smaller model or reduce context.".into())
        } else {
            state.memory_interruptions.get(&self.alias).filter(|(epoch,_,confirmed)|*epoch>attempt && *confirmed).map(|(_,message,_)|message.clone())
        }
    }
    fn memory_release_pending(&self, failed: bool) -> bool {
        let Some(attempt)=self.forwarded_epoch else {return false;};
        self.admission.lock().is_ok_and(|state|state.memory_interruptions.iter().any(|(alias,(epoch,_,confirmed))|
            (self.alias==*alias || self.alias=="*" && failed) && *epoch>attempt && !*confirmed))
    }
    async fn memory_interruption_after_release(&self, failed: bool) -> Option<String> {
        let deadline=tokio::time::Instant::now()+Duration::from_secs(4);
        while self.memory_release_pending(failed) && tokio::time::Instant::now()<deadline {tokio::time::sleep(Duration::from_millis(10)).await;}
        if failed {self.correlated_memory_interruption(true)}else{self.memory_interruption()}
    }



}
impl Drop for RequestAdmission {
    fn drop(&mut self) {
        if let Ok(mut admission) = self.admission.lock() {
            if let Some(count) = admission.active.get_mut(&self.alias) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    admission.active.remove(&self.alias);
                    record_finished(&mut admission,&self.alias);
                }
            }
        }
    }
}
/// Blocks new work for one profile while its explicit load/unload is checked.
/// Other profiles keep accepting requests and existing streams are untouched.
pub(crate) struct ModelActionGuard {
    admission: Arc<Mutex<Admission>>,
    alias: String,
}
impl Drop for ModelActionGuard {
    fn drop(&mut self) {
        if let Ok(mut state) = self.admission.lock() {
            state.transitions.remove(&self.alias);
        }
    }
}
fn begin_model_action(admission:&Arc<Mutex<Admission>>,alias:&str)->Result<ModelActionGuard,String>{
    let mut state=admission.lock().map_err(|_|"Provider request activity unavailable")?;
    if state.updating || state.transitions.contains(alias){return Err("Wait for the provider's current model operation to finish".into());}
    if state.active.contains_key("*") || state.active.get(alias).copied().unwrap_or(0)>0{return Err("Wait for this model's current requests to finish before unloading it".into());}
    state.transitions.insert(alias.into());
    Ok(ModelActionGuard{admission:admission.clone(),alias:alias.into()})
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
    if state.transitions.contains(&alias) || alias == "*" && !state.transitions.is_empty() {
        return Err("This model is being loaded or unloaded. Retry the request shortly.".into());
    }
    *state.active.entry(alias.clone()).or_default() += 1;
    Ok(RequestAdmission {
        admission: admission.clone(),
        alias,
        started: chrono::Utc::now(),
        forwarded_at: None,
        forwarded_epoch: None,
        diagnostic_id: uuid::Uuid::new_v4().to_string(),
    })
}
type RuntimeLogs = Arc<
    std::sync::RwLock<
        Option<std::sync::Weak<Mutex<std::collections::VecDeque<crate::runner::LogEntry>>>>,
    >,
>;

pub(crate) type RecoveryPermission = Arc<dyn Fn() -> bool + Send + Sync>;
pub(crate) type MemoryRecovery = Arc<dyn Fn(RecoveryPermission) -> Result<(),String> + Send + Sync>;

struct GatewayRoute {
    backend: String,
    catalog: Arc<Value>,
}
impl ApiServer {
    pub(crate) fn set_runtime_logs(
        &self,
        logs: Arc<Mutex<std::collections::VecDeque<crate::runner::LogEntry>>>,
    ) {
        if let Ok(mut slot) = self.runtime_logs.write() {
            *slot = Some(Arc::downgrade(&logs));
        }
    }
    pub(crate) fn set_load_policy(&self,settings:&Settings,default_backend:&str){
        if let Ok(mut policy)=self.load_policy.write(){
            let lock = policy.preset_lock.clone(); let fit = policy.fit.clone();
            *policy=load_admission::Policy::from_settings(settings,default_backend);
            policy.preset_lock = lock; policy.fit = fit;
        }
    }
    #[cfg(test)]
    pub(crate) fn release_for_memory_pressure(&self, backend: &str) -> Result<(),String> {
        (self.memory_recovery(backend.to_owned()))(Arc::new(||true))
    }
    /// Keep only accounting/log handles in the monitor callback. Capturing an
    /// ApiServer clone would keep the listener bound until its sampler exits,
    /// breaking a legitimate immediate Stop -> Start on the same API port.
    pub(crate) fn memory_recovery(&self, backend: String) -> MemoryRecovery {
        let admission=self.admission.clone();let logs=self.runtime_logs.clone();
        Arc::new(move |permitted| {
            let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e|e.to_string())?;
            let client=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().map_err(|e|e.to_string())?;
            let alias=runtime.block_on(load_admission::release_for_pressure(admission.clone(),&client,&backend,permitted))?;
            record_runtime_log(&logs,format!("Unloaded {alias} to restore the memory reserve; provider API remains online"));
            Ok(())
        })
    }
    pub(crate) fn set_cold_fit(&self, path: std::path::PathBuf, report: Option<crate::runner::runtime_selection::RuntimeDevices>, auto_device: Option<String>) -> Result<(),String> {
        self.load_policy.write().map_err(|_|"Model allocation settings are unavailable")?.configure_cold_fit(load_admission::ColdFit {path,report,auto_device})
    }
    pub(crate) fn load_preset_lock(&self) -> Result<Arc<Mutex<()>>,String> {
        self.load_policy.read().map(|p|p.preset_lock.clone()).map_err(|_| "Model allocation settings are unavailable".into())
    }
    pub(crate) fn shared_memory_scheduling(&self)->bool{self.load_policy.read().is_ok_and(|policy|policy.shared_memory_scheduling())}
    pub(crate) async fn acquire_model_load(&self,backend:&str,alias:&str)->Result<Option<load_admission::LoadGuard>,String>{
        let client=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().map_err(|error|error.to_string())?;
        load_admission::acquire(self.load_gate.clone(),self.load_policy.clone(),self.admission.clone(),&client,backend,alias,false).await
    }
    pub(crate) fn begin_model_action(&self, alias: &str) -> Result<ModelActionGuard, String> {
        begin_model_action(&self.admission,alias)
    }
    pub(crate) fn model_load_failure(&self, alias: &str, since: chrono::DateTime<chrono::Utc>) -> Option<crate::runner::failure::FailureReason> {
        let logs=self.runtime_logs.read().ok()?.as_ref()?.upgrade()?;
        let logs=logs.lock().ok()?;
        crate::runner::failure::model_diagnosis(&logs,alias,since)
    }
    pub(crate) fn record_model_control(&self, message: String) { record_runtime_log(&self.runtime_logs,message); }
    pub(crate) fn mark_model_ready(&self, alias: &str) {
        if let Ok(mut state) = self.admission.lock() {
            record_finished(&mut state,alias);
        }
    }
    pub fn begin_update(&self, affected: &BTreeSet<String>) -> Result<CatalogUpdateGuard, String> {
        let mut state = self
            .admission
            .lock()
            .map_err(|_| "Provider request activity unavailable")?;
        if state.updating || !state.transitions.is_empty() {
            return Err("Wait for the provider's current model operation to finish".into());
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
                "transitioningAliases":state.transitions.iter().collect::<Vec<_>>(), "lastRequestFinishedAt":state.last_finished,"activeByAlias":state.active,"waitingByAlias":state.waiting_load, "activeRequests":state.active.values().sum::<usize>(),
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
        let runtime_logs = RuntimeLogs::default();
        let serving_logs = runtime_logs.clone();
        let load_gate=Arc::new(tokio::sync::Mutex::new(()));
        let serving_load_gate=load_gate.clone();
        let load_policy=Arc::new(std::sync::RwLock::new(load_admission::Policy::default()));
        let serving_load_policy=load_policy.clone();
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
                        runtime_logs: serving_logs,
                        load_gate:serving_load_gate,
                        load_policy:serving_load_policy,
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
            runtime_logs,
            load_gate,
            load_policy,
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
    let mut request_admission = if model_affecting(&method, &path, &query) {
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
    let mut load_guard=if let Some(request)=request_admission.as_ref(){
        match load_admission::acquire(state.load_gate.clone(),state.load_policy.clone(),state.admission.clone(),&state.client,&route.backend,&request.alias,true).await{
            Ok(guard)=>guard,
            Err(message)=>return error(StatusCode::SERVICE_UNAVAILABLE,&message),
        }
    }else{None};
    if let Some(request)=request_admission.as_mut() {
        if let Err(message)=request.mark_forwarded() {return error(StatusCode::SERVICE_UNAVAILABLE,&message);}
    }
    let target = format!("{}{path_and_query}", route.backend);
    let upstream=state.client.request(method,target).headers(headers).body(body).send();
    tokio::pin!(upstream);
    let result=if load_guard.is_some(){
        let ready=load_admission::wait_until_loaded(&state.client,&route.backend,&request_admission.as_ref().unwrap().alias);
        tokio::pin!(ready);
        tokio::select!{
            result=&mut upstream=>result,
            _=&mut ready=>{drop(load_guard.take());upstream.await}
        }
    }else{upstream.await};
    match result {
        Ok(mut upstream) => {
            if upstream.status().is_server_error() {
                if let Some(request)=request_admission.as_ref() {
                    if let Some(message)=request.memory_interruption_after_release(true).await {
                        return error(StatusCode::SERVICE_UNAVAILABLE,&message);
                    }
                }
            }
            // The native router finishes loading before forwarding to a child.
            // Release admission serialization before streaming its generation.
            drop(load_guard);
            let mut response = Response::builder().status(upstream.status());
            for (name, value) in upstream.headers() {
                if !matches!(
                    name.as_str(),
                    "connection" | "transfer-encoding" | "content-length"
                ) {
                    response = response.header(name, value);
                }
            }
            // A router child can fail before it returns an inference response.
            // Its public error is generic; only augment it with a safe reason
            // from this request's current child, never raw runtime log text.
            let inspect_error = upstream.status() == StatusCode::INTERNAL_SERVER_ERROR
                && request_admission.is_some()
                && !upstream.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.starts_with("text/event-stream"));
            let mut prefix = Vec::new();
            let mut body_error = None;
            if inspect_error {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                let mut complete = false;
                while prefix.len() <= 64 * 1024 {
                    match tokio::time::timeout_at(deadline, upstream.chunk()).await {
                        Ok(Ok(Some(chunk))) => prefix.extend_from_slice(&chunk),
                        Ok(Ok(None)) => { complete = true; break; }
                        Ok(Err(error)) => { body_error = Some(error); break; }
                        Err(_) => break,
                    }
                }
                if complete && prefix.len() <= 64 * 1024 {
                    let request = request_admission.as_ref().unwrap();
                    if is_generic_load_error(&prefix, &request.alias) {
                        // stderr/stdout readers can trail the terminal HTTP error.
                        // Wait only for this model's diagnostic, never hold locks
                        // across a wait, retry inference, or delay successful SSE.
                        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
                        let reason = loop {
                            let reason = current_load_diagnosis(&state, request);
                            if reason.is_some() || tokio::time::Instant::now() >= deadline { break reason; }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        };
                        if let Some(bytes) = enrich_load_error(&prefix, request, reason) {
                            record_load_diagnostic(&state, request, reason);
                            return response.header("x-hstudio-diagnostic-id", &request.diagnostic_id).body(Body::from(bytes)).unwrap();
                        }
                    }
                }
            }
            // Unrecognized errors and successful SSE responses retain the
            // upstream bytes. A bounded diagnostic read must not truncate them.
            let prefix = futures_util::stream::once(async move {
                Ok::<_, reqwest::Error>(axum::body::Bytes::from(prefix))
            });
            let stream = prefix
                .chain(futures_util::stream::iter(body_error.map(Err)))
                .chain(upstream.bytes_stream());
            let event_stream = upstream_is_event_stream(&response);
            let stream: std::pin::Pin<Box<dyn futures_util::Stream<Item=Result<axum::body::Bytes,std::io::Error>>+Send>> = if event_stream {
                Box::pin(gateway_sse::complete_events(stream))
            } else { Box::pin(stream.map(|chunk|chunk.map_err(std::io::Error::other))) };
            let stream = futures_util::stream::unfold(
                (stream, request_admission, false),
                move |(mut stream, guard, ended)| async move {
                    if ended { return None; }
                    let chunk = stream.next().await;
                    let transport_failed=chunk.as_ref().is_some_and(|chunk|chunk.as_ref().err().is_some_and(|error|error.get_ref().is_some_and(|source|source.is::<reqwest::Error>())));
                    let interruption=if let Some(request)=guard.as_ref() {request.memory_interruption_after_release(transport_failed).await}else{None};
                    if let Some(message) = interruption {
                        let error = if event_stream {
                            Ok(axum::body::Bytes::from(format!("data: {}\n\n",json!({"error":{"message":message,"type":"memory_pressure"}}))))
                        } else { Err(std::io::Error::other(message)) };
                        return Some((error,(stream,guard,true)));
                    }
                    match chunk {
                        Some(Err(error)) if event_stream => {
                            let event=axum::body::Bytes::from(format!("data: {}\n\n",json!({"error":{"message":error.to_string(),"type":"upstream_stream_error"}})));
                            Some((Ok(event),(stream,guard,true)))
                        }
                        chunk => chunk.map(|chunk|(chunk,(stream,guard,false))),
                    }
                },
            );
            response.body(Body::from_stream(stream)).unwrap()
        }
        Err(_) => {
            let message=if let Some(request)=request_admission.as_ref() {request.memory_interruption_after_release(true).await}else{None};
            error(StatusCode::BAD_GATEWAY,&message.unwrap_or_else(||"Local provider unavailable".into()))
        },
    }
}

fn record_runtime_log(runtime_logs: &RuntimeLogs, message: String) {
    let Some(logs)=runtime_logs.read().ok().and_then(|slot|slot.as_ref().and_then(std::sync::Weak::upgrade)) else{return;};
    if let Ok(mut logs)=logs.lock(){
        if logs.len()>=1000{logs.pop_front();}
        logs.push_back(crate::runner::LogEntry{timestamp:chrono::Utc::now().to_rfc3339(),level:"info".into(),message});
    };
}

fn upstream_is_event_stream(response: &axum::http::response::Builder) -> bool {
    response.headers_ref().and_then(|h|h.get(header::CONTENT_TYPE)).and_then(|v|v.to_str().ok()).is_some_and(|v|v.starts_with("text/event-stream"))
}

fn is_generic_load_error(bytes: &[u8], alias: &str) -> bool {
    serde_json::from_slice::<Value>(bytes).ok().is_some_and(|value|
        value.pointer("/error/message").and_then(Value::as_str) == Some(format!("model name={alias} failed to load").as_str()))
}
fn current_load_diagnosis(state: &Gateway, request: &RequestAdmission) -> Option<crate::runner::failure::FailureReason> {
    let logs = state.runtime_logs.read().ok()?.as_ref()?.upgrade()?;
    let entries = logs.lock().ok()?;
    crate::runner::failure::model_diagnosis(&entries, &request.alias, request.forwarded_at.unwrap_or(request.started))
}
fn record_load_diagnostic(state: &Gateway, request: &RequestAdmission, reason: Option<crate::runner::failure::FailureReason>) {
    let Some(logs) = state.runtime_logs.read().ok().and_then(|slot| slot.as_ref().and_then(std::sync::Weak::upgrade)) else { return; };
    let Ok(mut entries) = logs.lock() else { return; };
        if entries.len() >= 1000 { entries.pop_front(); }
        entries.push_back(crate::runner::LogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(), level: "error".into(),
            message: format!("Model load diagnostic {}: profile {}, {}", request.diagnostic_id,
                request.alias.chars().filter(|c| !c.is_control()).take(128).collect::<String>(), reason.map(|r| r.kind).unwrap_or("unknown_load_failure")),
        });
}
fn enrich_load_error(bytes: &[u8], request: &RequestAdmission, reason: Option<crate::runner::failure::FailureReason>) -> Option<Vec<u8>> {
    if !is_generic_load_error(bytes, &request.alias) { return None; }
    let mut value: Value = serde_json::from_slice(bytes).ok()?;
    let fallback = format!("The runtime did not report a specific cause. Open Activity on the provider device and find diagnostic {} for the loading details.", request.diagnostic_id);
    let error = value.get_mut("error")?.as_object_mut()?;
    error.insert("message".into(), json!(format!("Model failed to load. {}", reason.map(|r| r.message).unwrap_or(&fallback))));
    error.entry("h_studio").or_insert_with(|| json!({
        "diagnostic_id": request.diagnostic_id,
        "reason": reason.map(|r| r.kind).unwrap_or("unknown_load_failure"),
        "cause_identified": reason.is_some(),
    }));
    serde_json::to_vec(&value).ok()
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
    // Only loaded children have an allocated context. Native training limits
    // and unloaded presets must never masquerade as an Auto-fit allocation.
    let aliases=result.as_ref().and_then(|value|value.get("data").or_else(||value.get("models"))).and_then(Value::as_array)
        .into_iter().flatten().filter(|model|matches!(model.pointer("/status/value").and_then(Value::as_str),Some("loaded"|"sleeping")))
        .filter_map(|model|model["id"].as_str().map(str::to_owned)).collect::<Vec<_>>();
    let contexts=futures_util::future::join_all(aliases.into_iter().map(|alias|async move {
        let query=url::form_urlencoded::Serializer::new(String::new()).append_pair("model",&alias).append_pair("autoload","false").finish();
        let context=tokio::time::timeout(Duration::from_millis(750),async {
            let mut response=state.client.get(format!("{}/props?{query}",route.backend)).send().await.ok()?;
            if !response.status().is_success(){return None;}
            let mut bytes=Vec::new();
            while let Some(chunk)=response.chunk().await.ok()? {if bytes.len().saturating_add(chunk.len())>512*1024{return None;}bytes.extend_from_slice(&chunk);}
            let props:Value=serde_json::from_slice(&bytes).ok()?;
            props["default_generation_settings"]["n_ctx"].as_u64().filter(|value|*value>0&&*value<=u64::from(u32::MAX))
        }).await.ok().flatten();
        (alias,context)
    })).await.into_iter().collect::<BTreeMap<_,_>>();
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
                    if let Some(Some(context))=entry["id"].as_str().and_then(|alias|contexts.get(alias)) {
                        entry["h_studio"]["model"]["contextTokens"]=json!(context);
                        entry["meta"]["n_ctx"]=json!(context);
                        entry["context_length"]=json!(context);
                    }
                }
            }
        }
    }
    catalog
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn queued_requests_do_not_inherit_interruptions_from_an_older_generation() {
        let admission=Arc::new(Mutex::new(Admission::default()));
        let interrupt=|alias:&str,message:&str|{let mut state=admission.lock().unwrap();state.memory_epoch+=1;let epoch=state.memory_epoch;state.memory_interruptions.insert(alias.into(),(epoch,message.into(),true));};
        let mut queued=admit(&admission,"a".into()).unwrap();
        interrupt("a","old interruption");
        assert!(queued.memory_interruption().is_none());
        admission.lock().unwrap().transitions.insert("a".into());
        assert!(queued.mark_forwarded().is_err());assert!(queued.forwarded_at.is_none());
        admission.lock().unwrap().transitions.remove("a");
        queued.mark_forwarded().unwrap();
        assert!(queued.memory_interruption().is_none());
        interrupt("a","current interruption");
        assert_eq!(queued.memory_interruption().as_deref(),Some("current interruption"));
        let mut unknown=admit(&admission,"*".into()).unwrap();unknown.mark_forwarded().unwrap();
        interrupt("b","unknown model interrupted");
        assert!(unknown.memory_interruption().is_none(),"Unrelated unloads cannot abort a healthy unknown-model stream");
        assert!(unknown.correlated_memory_interruption(true).is_some());
    }

    #[tokio::test(flavor="multi_thread",worker_threads=3)]
    async fn an_unknown_model_stream_survives_an_unrelated_model_unload() {
        use axum::routing::{get,post};use std::sync::atomic::{AtomicBool,Ordering};
        let idle=Arc::new(AtomicBool::new(true));let catalog_idle=idle.clone();let finish=Arc::new(tokio::sync::Notify::new());let stream_finish=finish.clone();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move {
            let app=Router::new().route("/models",get(move ||{let idle=catalog_idle.clone();async move {Json(json!({"data":[
                {"id":"a","status":{"value":"loaded"},"memory":{"effective":{"devices":[{"kind":"host","model":1,"context":0,"compute":0}]}}},
                {"id":"b","status":{"value":if idle.load(Ordering::SeqCst){"loaded"}else{"unloaded"}},"memory":{"effective":{"devices":[{"kind":"host","model":2,"context":0,"compute":0}]}}}
            ]}))}})).route("/models/unload",post(move |Json(body):Json<Value>|{let idle=idle.clone();let finish=finish.clone();async move {assert_eq!(body["model"],"b");idle.store(false,Ordering::SeqCst);finish.notify_one();Json(json!({"success":true}))}}))
            .route("/v1/chat/completions",post(move ||{let finish=stream_finish.clone();async move {
                let stream=futures_util::stream::unfold((0,finish),|(step,finish)|async move{match step{0=>Some((Ok::<_,std::io::Error>("data: {\"content\":\"valid\"}\n\n"),(1,finish))),1=>{finish.notified().await;Some((Ok("data: [DONE]\n\n"),(2,finish)))},_=>None}});
                Response::builder().header("content-type","text/event-stream").body(Body::from_stream(stream)).unwrap()
            }}));axum::serve(listener,app).await.unwrap();
        });
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());let api=ApiServer::start(listener,backend.clone(),json!({"data":[]})).unwrap();let client=reqwest::Client::new();
        let mut response=client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"stream":true})).send().await.unwrap();
        assert!(response.chunk().await.unwrap().unwrap().starts_with(b"data:"));let recovery=api.clone();tokio::task::spawn_blocking(move ||recovery.release_for_memory_pressure(&backend)).await.unwrap().unwrap();
        let rest=response.text().await.unwrap();assert!(rest.contains("[DONE]"));assert!(!rest.contains("memory_pressure"));
        drop(api);native.abort();
    }

    #[tokio::test(flavor="multi_thread",worker_threads=2)]
    async fn oversized_native_event_becomes_a_readable_sse_error_after_prior_valid_events() {
        use axum::routing::post;
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move{axum::serve(listener,Router::new().route("/v1/chat/completions",post(||async{
            let mut bytes=b"data: {\"content\":\"prior valid event\"}\n\ndata: ".to_vec();bytes.resize(bytes.len()+crate::agent::MAX_STREAM_EVENT_BYTES+1,b'x');bytes.extend_from_slice(b"\n\n");
            Response::builder().header("content-type","text/event-stream").body(Body::from(bytes)).unwrap()
        }))).await.unwrap()});
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());let api=ApiServer::start(listener,backend,json!({"data":[]})).unwrap();
        let text=reqwest::Client::new().post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"a","stream":true})).send().await.unwrap().text().await.unwrap();
        assert!(text.contains("prior valid event"));assert!(text.contains("upstream_stream_error"));assert!(text.contains("8 MB"));assert!(text.len()<2048);
        for event in text.split("\n\n").filter_map(|event|event.strip_prefix("data: ")) {serde_json::from_str::<Value>(event).unwrap();}
        drop(api);native.abort();
    }

    #[test]
    fn a_retained_memory_callback_does_not_keep_the_provider_listener_alive() {
        let listener=bind_owned_listener("127.0.0.1:0".parse().unwrap()).unwrap();let address=listener.local_addr().unwrap();
        let api=ApiServer::start_empty(listener).unwrap();let recovery=api.memory_recovery("http://127.0.0.1:1".into());
        drop(api);
        let rebound=bind_owned_listener(address).expect("Stop must release the API before the guard thread releases its callback");
        assert_eq!(rebound.local_addr().unwrap(),address);
        drop(recovery);
    }

    #[tokio::test(flavor="multi_thread",worker_threads=3)]
    async fn memory_release_errors_the_affected_stream_and_keeps_api_available() {
        use axum::routing::{get,post};
        for succeeds in [true,false] {
        use std::sync::atomic::{AtomicBool,Ordering};
        let released=Arc::new(tokio::sync::Notify::new());
        let loaded=Arc::new(AtomicBool::new(true));
        let (catalog_loaded,unload_loaded,unload_notify,stream_notify)=(loaded.clone(),loaded.clone(),released.clone(),released.clone());
        let backend_listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend=format!("http://{}",backend_listener.local_addr().unwrap());
        let backend_task=tokio::spawn(async move {
            let app=Router::new().route("/models",get(move || {
                let loaded=catalog_loaded.clone(); async move { Json(json!({"data":[{"id":"a","status":{"value":if loaded.load(Ordering::SeqCst){"loaded"}else{"unloaded"}}}]})) }
            })).route("/models/unload",post(move || {
                let loaded=unload_loaded.clone();let released=unload_notify.clone();async move { if succeeds {loaded.store(false,Ordering::SeqCst);}released.notify_one();(if succeeds {StatusCode::OK}else{StatusCode::BAD_REQUEST},Json(json!({"success":succeeds}))) }
            })).route("/health",get(||async {"ok"})).route("/v1/chat/completions",post(move || {
                let released=stream_notify.clone();async move {
                    let stream=futures_util::stream::unfold((0,released),move |(step,released)|async move {
                        match step {
                            0=>Some((Ok::<_,std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n"),(1,released))),
                            1=>Some((Ok("data: {\"choices\":[{\"delta\":{\"content\":\"par"),(2,released))),
                            2=>{released.notified().await;if succeeds {None}else{Some((Ok("tial\"}}]}\n\ndata: [DONE]\n\n"),(3,released)))}},
                            _=>None,
                        }
                    });Response::builder().header("content-type","text/event-stream").body(Body::from_stream(stream)).unwrap()
                }
            }));axum::serve(backend_listener,app).await.unwrap();
        });
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let server=ApiServer::start(listener,backend.clone(),json!({"data":[]})).unwrap();
        let client=reqwest::Client::builder().no_proxy().build().unwrap();
        let mut response=client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"a","stream":true})).send().await.unwrap();
        let first=response.chunk().await.unwrap().unwrap();assert!(first.starts_with(b"data: {"));
        let recovery=server.clone();let recovery=tokio::task::spawn_blocking(move || recovery.release_for_memory_pressure(&backend)).await.unwrap();
        assert_eq!(recovery.is_ok(),succeeds);
        let rest=response.text().await.unwrap();
        let text=String::from_utf8(first.to_vec()).unwrap()+&rest;
        assert_eq!(text.contains("memory_pressure"),succeeds);assert_eq!(text.contains("[DONE]"),!succeeds);
        for frame in text.split("\n\n").filter_map(|frame|frame.strip_prefix("data: ")).filter(|data|*data!="[DONE]") {
            serde_json::from_str::<Value>(frame).expect("Memory failure must be its own valid SSE event, never appended to partial JSON");
        }
        assert!(client.get(format!("{endpoint}/health")).send().await.unwrap().status().is_success());
        let other=admit(&server.admission,"b".into()).unwrap();assert!(other.memory_interruption().is_none());drop(other);
        let later=admit(&server.admission,"a".into()).unwrap();assert!(later.memory_interruption().is_none(),"Completed pressure must not poison new requests");drop(later);
        drop(server);backend_task.abort();
        }
    }

    #[cfg(unix)]
    #[test]
    fn owned_listener_rebinds_after_server_closes_a_health_connection_first() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpStream};
        let listener = bind_owned_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(address).unwrap();
        let (mut accepted, _) = listener.accept().unwrap();
        for stream in [&client, &accepted] {
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        }
        let request = b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        client.write_all(request).unwrap();
        let mut read_request = vec![0; request.len()];
        accepted.read_exact(&mut read_request).unwrap();
        assert_eq!(read_request, request);
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";
        accepted.write_all(response).unwrap();
        let mut read_response = vec![0; response.len()];
        client.read_exact(&mut read_response).unwrap();
        assert_eq!(read_response, response);
        // Complete the FIN handshake with the server as the active closer.
        accepted.shutdown(Shutdown::Write).unwrap();
        assert_eq!(client.read(&mut [0]).unwrap(), 0);
        client.shutdown(Shutdown::Write).unwrap();
        assert_eq!(accepted.read(&mut [0]).unwrap(), 0);
        drop(accepted);
        drop(client);
        drop(listener);
        let rebound = bind_owned_listener(address).expect("TIME_WAIT must not prevent an owned endpoint restart");
        assert_eq!(rebound.local_addr().unwrap(), address);
    }

    #[test]
    fn owned_listener_refuses_an_occupied_owned_or_external_endpoint() {
        let owned = bind_owned_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let owned_address = owned.local_addr().unwrap();
        assert_eq!(bind_owned_listener(owned_address).unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
        assert_eq!(owned.local_addr().unwrap(), owned_address);
        let external = TcpListener::bind("127.0.0.1:0").unwrap();
        let external_address = external.local_addr().unwrap();
        assert_eq!(bind_owned_listener(external_address).unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
        assert_eq!(external.local_addr().unwrap(), external_address);
    }

    #[cfg(unix)]
    #[test]
    fn owned_listener_refuses_an_existing_reused_wildcard_endpoint() {
        use socket2::{Domain, Protocol, Socket, Type};
        for (wildcard, local) in [("0.0.0.0:0", "127.0.0.1"), ("[::]:0", "::1")] {
            let wildcard: std::net::SocketAddr = wildcard.parse().unwrap();
            let domain = if wildcard.is_ipv6() { Domain::IPV6 } else { Domain::IPV4 };
            let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP)).unwrap();
            socket.set_reuse_address(true).unwrap();
            if wildcard.is_ipv6() { socket.set_only_v6(true).unwrap(); }
            socket.bind(&wildcard.into()).unwrap();
            socket.listen(128).unwrap();
            let existing: TcpListener = socket.into();
            let target = std::net::SocketAddr::new(local.parse().unwrap(), existing.local_addr().unwrap().port());
            assert_eq!(bind_owned_listener(target).unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
            assert!(std::net::TcpStream::connect_timeout(&target, Duration::from_secs(2)).is_ok());
        }
    }

    #[tokio::test]
    async fn owned_provider_restarts_immediately_after_real_health_requests() {
        let mut listener = bind_owned_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = listener.local_addr().unwrap();
        for _ in 0..3 {
            let server = ApiServer::start_empty(listener).unwrap();
            let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
            let response = client.get(format!("http://{address}/health")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.json::<Value>().await.unwrap()["status"], "ok");
            drop(server);
            drop(client);
            listener = bind_owned_listener(address).expect("stopping the provider must release its endpoint immediately");
        }
    }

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
    fn load_error_enrichment_preserves_code_and_refuses_unrelated_errors() {
        let admission = Arc::new(Mutex::new(Admission::default()));
        let request = admit(&admission, "coder".into()).unwrap();
        let original = br#"{"error":{"code":500,"message":"model name=coder failed to load","type":"server_error"},"extra":"preserved"}"#;
        let value: Value = serde_json::from_slice(
            &enrich_load_error(original, &request, Some(crate::runner::failure::FailureReason {kind: "test", message: "Safe explanation."})).unwrap(),
        )
        .unwrap();
        assert_eq!(value["error"]["code"], 500);
        assert_eq!(value["error"]["type"], "server_error");
        assert_eq!(value["extra"], "preserved");
        assert_eq!(value["error"]["h_studio"]["reason"], "test");
        assert_eq!(value["error"]["h_studio"]["cause_identified"], true);
        let unknown: Value = serde_json::from_slice(&enrich_load_error(original, &request, None).unwrap()).unwrap();
        assert_eq!(unknown["error"]["h_studio"]["reason"], "unknown_load_failure");
        assert_eq!(unknown["error"]["h_studio"]["cause_identified"], false);
        assert!(unknown["error"]["message"].as_str().unwrap().contains(&request.diagnostic_id));
        assert_eq!(
            value["error"]["message"],
            "Model failed to load. Safe explanation."
        );
        for original in [
            br#"{"error":{"message":"model name=other failed to load"}}"#.as_slice(),
            br#"{"error":{"message":"generation failed"}}"#,
            b"not json",
        ] {
            assert!(enrich_load_error(original, &request, None).is_none());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn model_failure_explains_current_child_without_exposing_private_logs() {
        use axum::routing::post;
        use std::sync::atomic::{AtomicU16, Ordering};
        let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", backend_listener.local_addr().unwrap());
        let logs = Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let backend_logs = logs.clone();
        let status = Arc::new(AtomicU16::new(500));
        let backend_status = status.clone();
        let backend_task = tokio::spawn(async move {
            let app = Router::new().route("/v1/chat/completions", post(move || {
                let logs = backend_logs.clone();
                let status = backend_status.clone();
                async move {
                    for message in [
                        "spawning server instance with name=coder on port 60956",
                        "[60956] tensor secret/path/model.gguf of type 33 (TYPE_Q4_0_8_8 REMOVED, use Q4_0 with runtime repacking)",
                    ] {
                        logs.lock().unwrap().push_back(crate::runner::LogEntry {
                            timestamp: chrono::Utc::now().to_rfc3339(),
                            level: "info".into(), message: message.into(),
                        });
                    }
                    let status = StatusCode::from_u16(status.load(Ordering::Relaxed)).unwrap();
                    (status, Json(json!({"error":{"code":500,"message":"model name=coder failed to load","type":"server_error"}})))
                }
            }));
            axum::serve(backend_listener, app).await.unwrap();
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = ApiServer::start(listener, backend, json!({"data":[]})).unwrap();
        server.set_runtime_logs(logs);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for code in [500, 502, 503] {
            status.store(code, Ordering::Relaxed);
            let response = client
                .post(format!("{endpoint}/v1/chat/completions"))
                .json(&json!({"model":"coder"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), code);
            let value: Value = response.json().await.unwrap();
            assert_eq!(value["error"]["code"], 500);
            let message = value["error"]["message"].as_str().unwrap();
            if code == 500 {
                assert!(message.contains("standard Q4_0"));
            } else {
                assert_eq!(message, "model name=coder failed to load");
            }
            assert!(!message.contains("secret"));
        }
        drop(server);
        backend_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn load_failure_waits_for_late_logs_and_marks_an_unknown_cause_explicitly() {
        use axum::routing::post;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let logs = Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let backend_logs = logs.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/chat/completions", post(move |Json(input): Json<Value>| {
                let logs = backend_logs.clone();
                async move {
                    let alias = input["model"].as_str().unwrap().to_owned();
                    if alias == "late" {
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(40)).await;
                            for message in ["spawning server instance with name=late on port 60957", "[60957] invalid device: secret-path-device"] {
                                logs.lock().unwrap().push_back(crate::runner::LogEntry {
                                    timestamp: chrono::Utc::now().to_rfc3339(), level: "error".into(), message: message.into(),
                                });
                            }
                        });
                    }
                    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":{"code":500,"type":"server_error","message":format!("model name={alias} failed to load")},"extra":true})))
                }
            }))).await.unwrap();
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = ApiServer::start(listener, backend, json!({"data":[]})).unwrap();
        server.set_runtime_logs(logs.clone());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (alias, code) in [("late", "device_unavailable"), ("unknown", "unknown_load_failure")] {
            let response = client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":alias})).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let reference = response.headers()["x-hstudio-diagnostic-id"].to_str().unwrap().to_owned();
            uuid::Uuid::parse_str(&reference).unwrap();
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["extra"], true);
            assert_eq!(body["error"]["code"], 500);
            assert_eq!(body["error"]["h_studio"]["diagnostic_id"], reference);
            assert_eq!(body["error"]["h_studio"]["reason"], code);
            assert_eq!(body["error"]["h_studio"]["cause_identified"], alias == "late");
            assert!(!body.to_string().contains("secret-path"));
            assert!(logs.lock().unwrap().iter().any(|entry| entry.message.contains(&reference)));
        }
        drop(server);
        task.abort();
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
    fn manual_model_controls_preserve_other_streams_and_reject_busy_unload() {
        let server=ApiServer::start_empty(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let running=admit(&server.admission,"one".into()).unwrap();
        assert!(server.begin_model_action("one").is_err());
        let action=server.begin_model_action("two").unwrap();
        assert!(admit(&server.admission,"two".into()).is_err());
        assert!(admit(&server.admission,"*".into()).is_err());
        let other=admit(&server.admission,"one".into()).unwrap();
        assert!(server.begin_update(&BTreeSet::new()).is_err());
        assert_eq!(server.activity_snapshot()["transitioningAliases"],json!(["two"]));
        drop(other);drop(running);
        assert!(server.activity_snapshot()["lastRequestFinishedAt"]["one"].is_string());
        drop(action);
        assert!(admit(&server.admission,"two".into()).is_ok());
        let unknown=admit(&server.admission,"*".into()).unwrap();
        assert!(server.begin_model_action("one").is_err());
        drop(unknown);
    }

    #[tokio::test]
    async fn public_model_catalog_reports_allocated_context_without_waking_unloaded_models() {
        use axum::{routing::get,extract::Query};
        use std::sync::atomic::{AtomicBool,AtomicUsize,Ordering};
        let loaded=Arc::new(AtomicBool::new(false));let visible=loaded.clone();
        let props_calls=Arc::new(AtomicUsize::new(0));let calls=props_calls.clone();
        let app=Router::new().route("/models",get(move||{let visible=visible.clone();async move{Json(json!({"data":[{"id":"one","context_length":262144,"status":{"value":if visible.load(Ordering::SeqCst){"loaded"}else{"unloaded"}}}]}))}}))
            .route("/props",get(move|Query(query):Query<BTreeMap<String,String>>|{let calls=calls.clone();async move{
                assert_eq!(query.get("autoload").map(String::as_str),Some("false"));assert_eq!(query.get("model").map(String::as_str),Some("one"));
                calls.fetch_add(1,Ordering::SeqCst);Json(json!({"default_generation_settings":{"n_ctx":4096}}))
            }}));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move{axum::serve(listener,app).await.unwrap()});
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let catalog=json!({"object":"list","data":[{"id":"one","h_studio":{"provider":ProviderIdentity::hstudio(),"model":{"contextTokens":null,"modelContextTokens":262144}},"meta":{"n_ctx_train":262144}}]});
        let server=ApiServer::start(listener,backend,catalog).unwrap();let client=reqwest::Client::new();
        let first:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert!(first["data"][0]["h_studio"]["model"]["contextTokens"].is_null());assert_eq!(props_calls.load(Ordering::SeqCst),0);
        loaded.store(true,Ordering::SeqCst);
        let second:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert_eq!(second["data"][0]["context_length"],4096);
        assert_eq!(second["data"][0]["meta"]["n_ctx"],4096);
        assert_eq!(second["data"][0]["h_studio"]["model"]["contextTokens"],4096);
        assert_eq!(second["data"][0]["h_studio"]["model"]["modelContextTokens"],262144);
        assert_eq!(props_calls.load(Ordering::SeqCst),1);
        drop(server);native.abort();let _=native.await;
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
