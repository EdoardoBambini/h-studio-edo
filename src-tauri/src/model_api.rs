//! Public model descriptions are built from profile settings and GGUF headers,
//! never from tensor loading or a request to a model child.
#[path = "provider_admission.rs"]
mod load_admission;
#[path = "gateway_sse.rs"]
mod gateway_sse;
#[path = "provider_runtime_oom.rs"]
mod runtime_oom;
#[path = "model_load_progress.rs"]
mod model_load_progress;
pub(crate) use load_admission::wait_until_unloaded;
use crate::{gguf, image_api, image_tasks::ImageExecutor, library, settings::Settings};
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
        let vision = library::profile_image_input(p);
        details.capabilities.image_input = Some(vision);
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
            "meta":meta,"h_studio":{"configuration_id":p.id,"schema_version":1,"provider":ProviderIdentity::hstudio(),"model":details}});
        if let Some(n) = details.context_tokens { entry["context_length"] = json!(n); }
        if let Some(levels) = &details.capabilities.reasoning_effort_levels { entry["reasoning_effort_levels"] = json!(levels); }
        if let Some(default) = &details.capabilities.reasoning_effort_default { entry["reasoning_effort_default"] = json!(default); }
        let mut capabilities = json!({});
        for (key,value) in [("reasoning", details.capabilities.reasoning), ("tool_calls", details.capabilities.tool_calls),
            ("thinking_toggle", details.capabilities.thinking_toggle), ("reasoning_effort", details.capabilities.reasoning_effort)] {
            if let Some(value) = value { capabilities[key] = json!(value); }
        }
        capabilities["image_input"] = json!(vision);
        entry["capabilities"] = capabilities;
        entry["architecture"] = json!({
            "input_modalities": if vision { vec!["text", "image"] } else { vec!["text"] },
            "output_modalities": ["text"],
        });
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
    images: ImageGateway,
    load_gate: Arc<tokio::sync::Mutex<()>>,
    load_policy: Arc<std::sync::RwLock<load_admission::Policy>>,
    private_auth: Arc<str>,
    load_progress: Arc<Mutex<model_load_progress::Cache>>,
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
    images: ImageGateway,
    load_gate: Arc<tokio::sync::Mutex<()>>,
    load_policy: Arc<std::sync::RwLock<load_admission::Policy>>,
    private_auth: Arc<str>,
    load_progress: Arc<Mutex<model_load_progress::Cache>>,
}
#[derive(Default)]
struct Admission {
    updating: bool,
    generating_image: bool,
    active: BTreeMap<String, usize>,
    transitions: BTreeSet<String>,
    waiting_load: BTreeMap<String, usize>,
    last_finished: BTreeMap<String, chrono::DateTime<chrono::Utc>>,
    oom_recovery: Option<runtime_oom::RecoveryState>,
    oom_generation: u64,
}
/// Kept until the response body is consumed or dropped, including SSE streams.
struct RequestAdmission {
    admission: Arc<Mutex<Admission>>,
    alias: String,
    started: chrono::DateTime<chrono::Utc>,
    forwarded_at: Option<chrono::DateTime<chrono::Utc>>,
    was_ready: bool,
    existing_stream_control: bool,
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
        if !self.existing_stream_control && state.recovering_model(&self.alias) {
            return Err(runtime_oom::RECOVERING.into());
        }
        if state.transitions.contains(&self.alias) || self.alias == "*" && !state.transitions.is_empty() {
            return Err("Model memory is being released. Retry the request shortly.".into());
        }
        self.forwarded_at = Some(chrono::Utc::now());
        Ok(())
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
    if state.generating_image { return Err("Wait for image generation to finish".into()); }
    if state.recovering_model(alias) { return Err(runtime_oom::RECOVERING.into()); }
    if state.updating || state.transitions.contains(alias){return Err("Wait for the provider's current model operation to finish".into());}
    if state.active.contains_key("*") || state.active.get(alias).copied().unwrap_or(0)>0{return Err("Wait for this model's current requests to finish before unloading it".into());}
    state.transitions.insert(alias.into());
    Ok(ModelActionGuard{admission:admission.clone(),alias:alias.into()})
}
pub(crate) struct ImageAdmission(Arc<Mutex<Admission>>);
impl Drop for ImageAdmission {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() { state.generating_image = false; }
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
fn admit(admission: &Arc<Mutex<Admission>>, alias: String, existing_stream_control: bool) -> Result<RequestAdmission, String> {
    let mut state = admission
        .lock()
        .map_err(|_| "Provider request activity unavailable")?;
    if state.generating_image {
        return Err("Image generation is using the local engine's memory. Retry when it finishes.".into());
    }
    if state.updating {
        return Err("Model settings are being updated. Retry the request shortly.".into());
    }
    if !existing_stream_control && state.recovering_model(&alias) {
        return Err(runtime_oom::RECOVERING.into());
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
        was_ready: false,
        existing_stream_control,
        diagnostic_id: uuid::Uuid::new_v4().to_string(),
    })
}
type ImageGateway = Arc<std::sync::RwLock<Option<ImageExecutor>>>;
type RuntimeLogs = Arc<
    std::sync::RwLock<
        Option<std::sync::Weak<Mutex<std::collections::VecDeque<crate::runner::LogEntry>>>>,
    >,
>;

struct GatewayRoute {
    backend: String,
    backend_epoch: u64,
    catalog: Arc<Value>,
    private_catalog: Option<Arc<Value>>,
}
/// A fully built replacement, tied to the exact route it was prepared from.
/// Preparing it holds no admission or route lock and never touches the engine.
pub(crate) struct MetadataCatalogUpdate {
    expected: Arc<GatewayRoute>,
    replacement: Arc<GatewayRoute>,
}
fn settings_catalogs(settings: &Settings) -> Result<(Arc<Value>, Arc<Value>), String> {
    let runtime = library::runtime_settings(settings)?;
    let exposed: BTreeSet<_> = settings.model_profiles.iter().filter(|profile| profile.enabled).map(|profile| profile.id.as_str()).collect();
    let mut public = runtime.clone();
    public.model_profiles.retain(|profile| exposed.contains(profile.id.as_str()));
    Ok((Arc::new(catalog(&public)), Arc::new(catalog(&runtime))))
}
fn catalog_bindings(catalog: &Value) -> BTreeMap<String, Option<String>> {
    catalog["data"].as_array().into_iter().flatten().filter_map(|row| {
        Some((row["id"].as_str()?.to_owned(), row["h_studio"]["configuration_id"].as_str().map(str::to_owned)))
    }).collect()
}
const PRIVATE_AUTH_HEADER: &str = "x-hstudio-private-auth";
pub(crate) const PRIVATE_PROFILE_HEADER: &str = "x-hstudio-private-profile";
impl ApiServer {
    pub(crate) fn loading_progress(&self, alias: &str, state: &str) -> Option<Value> {
        let route=self.route.read().ok()?.clone();
        model_load_progress::get(&self.load_progress,&route,alias,state).and_then(|progress|serde_json::to_value(progress).ok())
    }
    /// Process-only credentials: never serialized into settings, IPC or JS.
    pub(crate) fn internal_headers(&self) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut secret = reqwest::header::HeaderValue::from_str(&self.private_auth).expect("generated private credential");
        secret.set_sensitive(true);
        headers.insert(PRIVATE_AUTH_HEADER, secret);
        headers
    }
    pub(crate) fn configure_settings(&self, backend: String, settings: &Settings) -> Result<(), String> {
        let (public_catalog, private_catalog) = settings_catalogs(settings)?;
        let mut route = self.route.write().map_err(|_| "Provider API routing unavailable")?;
        let changed = route.backend != backend;
        let backend_epoch = route.backend_epoch.wrapping_add(u64::from(changed));
        *route = Arc::new(GatewayRoute { backend, backend_epoch,
            catalog: public_catalog, private_catalog: Some(private_catalog) });
        if changed { if let Ok(mut state) = self.admission.lock() { state.oom_recovery = None; } }
        Ok(())
    }
    pub(crate) fn prepare_metadata_update(&self, settings: &Settings) -> Result<MetadataCatalogUpdate, String> {
        self.prepare_metadata_update_with(|| settings_catalogs(settings))
    }
    pub(crate) fn refresh_metadata(&self, settings: &Settings) -> Result<bool, String> {
        let update = self.prepare_metadata_update(settings)?;
        let stable = |catalog: &Value| {
            let mut value = catalog.clone();
            for row in value["data"].as_array_mut().into_iter().flatten() {
                if let Some(row) = row.as_object_mut() { row.remove("created"); }
            }
            value
        };
        if stable(&update.expected.catalog) == stable(&update.replacement.catalog)
            && update.expected.private_catalog.as_ref().map(|value| stable(value))
                == update.replacement.private_catalog.as_ref().map(|value| stable(value)) {
            return Ok(false);
        }
        self.publish_metadata_update(update)?;
        Ok(true)
    }
    fn prepare_metadata_update_with(&self, build: impl FnOnce() -> Result<(Arc<Value>, Arc<Value>), String>) -> Result<MetadataCatalogUpdate, String> {
        let expected = self.route.read().map_err(|_| "Provider API routing unavailable")?.clone();
        let (catalog, private_catalog) = build()?;
        let before = expected.private_catalog.as_deref().unwrap_or(&expected.catalog);
        if catalog_bindings(before) != catalog_bindings(&private_catalog) {
            return Err("Available models changed while preparing their settings. Try again.".into());
        }
        let replacement = Arc::new(GatewayRoute { backend:expected.backend.clone(), backend_epoch:expected.backend_epoch,
            catalog, private_catalog:Some(private_catalog) });
        Ok(MetadataCatalogUpdate { expected, replacement })
    }
    pub(crate) fn publish_metadata_update(&self, update: MetadataCatalogUpdate) -> Result<(), String> {
        // Preserve the route→admission lock order used by native publication.
        // A file/native transaction owns admission and can never be bypassed.
        let mut route = self.route.write().map_err(|_| "Provider API routing unavailable")?;
        let admission = self.admission.lock().map_err(|_| "Provider request activity unavailable")?;
        if admission.updating { return Err("Wait for the provider's current model operation to finish".into()); }
        if !Arc::ptr_eq(&route, &update.expected) {
            return Err("The provider changed while preparing model settings. Try again.".into());
        }
        *route = update.replacement;
        Ok(())
    }
    pub(crate) fn set_image_executor(&self, executor: ImageExecutor) {
        if let Ok(mut images) = self.images.write() {
            *images = Some(executor);
        }
    }
    pub(crate) fn admit_image(&self) -> Result<ImageAdmission, String> {
        let mut state = self.admission.lock().map_err(|_| "Provider request activity unavailable")?;
        if state.generating_image || state.updating || !state.active.is_empty()
            || !state.transitions.is_empty() || !state.waiting_load.is_empty() || state.oom_recovery.is_some() {
            return Err("Wait for the provider's current requests or model operations to finish before generating an image.".into());
        }
        state.generating_image = true;
        Ok(ImageAdmission(self.admission.clone()))
    }
    pub(crate) fn set_runtime_logs(
        &self,
        logs: Arc<Mutex<std::collections::VecDeque<crate::runner::LogEntry>>>,
    ) {
        if let Ok(mut slot) = self.runtime_logs.write() {
            *slot = Some(Arc::downgrade(&logs));
        }
    }
    pub(crate) fn set_load_policy(&self,settings:&Settings,default_backend:&str){
        let runtime = library::runtime_settings(settings).unwrap_or_else(|_| settings.clone());
        let settings = &runtime;
        if let Ok(mut policy)=self.load_policy.write(){
            let lock = policy.preset_lock.clone(); let fit = policy.fit.clone();
            *policy=load_admission::Policy::from_settings(settings,default_backend);
            policy.preset_lock = lock; policy.fit = fit;
        }
        if !settings.memory_protection_enabled() {
            if let Ok(mut state) = self.admission.lock() { state.oom_recovery = None; }
        }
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
        if state.updating || state.generating_image || !state.transitions.is_empty() {
            return Err("Wait for the provider's current model operation to finish".into());
        }
        if !affected.is_empty()
            && state
                .active
                .keys()
                .any(|alias| alias == "*" || affected.contains(alias))
        {
            return Err("Wait for the affected model's current requests to finish before changing its settings".into());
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
        let mut route = self.route.write().map_err(|_| "Provider API routing unavailable")?;
        let changed = route.backend != backend;
        let backend_epoch = route.backend_epoch.wrapping_add(u64::from(changed));
        *route = Arc::new(GatewayRoute { backend, backend_epoch, catalog: Arc::new(catalog), private_catalog: None });
        if changed {
            if let Ok(mut state) = self.admission.lock() { state.oom_recovery = None; }
        }
        Ok(())
    }
    pub fn start(listener: TcpListener, backend: String, catalog: Value) -> Result<Self, String> {
        let route = Arc::new(std::sync::RwLock::new(Arc::new(GatewayRoute {
            backend,
            backend_epoch: 0,
            catalog: Arc::new(catalog),
            private_catalog: None,
        })));
        let private_auth: Arc<str> = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()).into();
        let serving_auth = private_auth.clone();
        let serving_route = route.clone();
        let admission = Arc::new(Mutex::new(Admission::default()));
        let serving_admission = admission.clone();
        let runtime_logs = RuntimeLogs::default();
        let serving_logs = runtime_logs.clone();
        let load_progress=Arc::new(Mutex::new(model_load_progress::Cache::default()));
        let serving_progress=load_progress.clone();
        let images = ImageGateway::default();
        let serving_images = images.clone();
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
                    tokio::spawn(model_load_progress::watch(client.clone(),serving_route.clone(),serving_progress.clone()));
                    let app = Router::new().fallback(any(proxy)).with_state(Gateway {
                        route: serving_route,
                        client,
                        admission: serving_admission,
                        runtime_logs: serving_logs,
                        images: serving_images,
                        load_gate:serving_load_gate,
                        load_policy:serving_load_policy,
                        private_auth:serving_auth,
                        load_progress:serving_progress,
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
            images,
            load_gate,
            load_policy,
            private_auth,
            load_progress,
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
    use subtle::ConstantTimeEq;
    let private = request.headers().get(PRIVATE_AUTH_HEADER)
        .is_some_and(|value| bool::from(value.as_bytes().ct_eq(state.private_auth.as_bytes())));
    let request_private_profile = private.then(|| request.headers().get(PRIVATE_PROFILE_HEADER)
        .and_then(|value| value.to_str().ok()).map(str::to_owned)).flatten();
    if request.method() == Method::POST && request.uri().path() == image_api::GENERATIONS_PATH {
        let executor = state.images.read().ok().and_then(|images| images.clone());
        return image_api::generate(executor, request, private, request_private_profile).await;
    }
    if request.method() == Method::GET && matches!(request.uri().path(), "/v1/models" | "/models") {
        let executor = state.images.read().ok().and_then(|images| images.clone());
        let mut catalog = live_catalog(&state, &route, private).await;
        if let Some(executor) = executor {
            image_api::append_catalog(executor, &mut catalog, private).await;
        }
        let mut response =
            axum::response::IntoResponse::into_response(Json(catalog));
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
            .body(Body::from(json!({"error":{"message":"No text models are available through this API. Enable API access for a model in Models.","type":"invalid_request_error","code":"model_not_found"}}).to_string())).unwrap();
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
    // A public proxy can never turn a harness request into an owner request.
    headers.remove(PRIVATE_AUTH_HEADER);
    headers.remove(PRIVATE_PROFILE_HEADER);
    let mut body = match tokio::time::timeout(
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
    if !private && route.private_catalog.is_some() && !body.is_empty() {
        // Forward the exact JSON model identity we authorized. Different JSON
        // parsers must not disagree about duplicated model keys.
        let Ok(value) = serde_json::from_slice::<Value>(&body) else {
            return error(StatusCode::BAD_REQUEST, "Invalid JSON request");
        };
        body = axum::body::Bytes::from(serde_json::to_vec(&value).expect("parsed JSON"));
    }
    let mut request_admission = if model_affecting(&method, &path, &query) {
        let alias = request_alias(&body, &query);
        // Existing stream control must remain available while its requests drain.
        let existing_stream_control = matches!(path.as_str(),
            "/v1/stream" | "/v1/streams/lookup" | "/v1/chat/completions/control");
        match admit(&state.admission, alias, existing_stream_control) {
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
    if !private && route.private_catalog.is_some()
        && !matches!(path.as_str(), "/health" | "/v1/health")
        && !public_model_selected(&route.catalog, &body, &query) {
        return error(StatusCode::NOT_FOUND, "Model not available through this API");
    }
    if private {
        if let Some(expected) = request_private_profile.as_deref() {
            let alias = request_alias(&body, &query);
            if !route.private_catalog.as_deref().is_some_and(|catalog| catalog["data"].as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["id"] == alias && row["h_studio"]["configuration_id"] == expected))) {
                return error(StatusCode::NOT_FOUND, "The selected model configuration changed. Send the message again.");
            }
        }
    }
    if route.backend.is_empty() {
        return error(StatusCode::NOT_FOUND, "No text model configurations are available.");
    }
    let sleeping_model = if method == Method::GET && matches!(path.as_str(), "/props" | "/metrics") {
        // The native router can answer these reads from a sleeping child.
        load_admission::SleepingModel::Read
    } else if url::form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == "autoload")
        .is_some_and(|(_, value)| matches!(value.as_ref(), "false" | "0"))
    {
        // Passive token counts must not wake an idle model.
        load_admission::SleepingModel::KeepAsleep
    } else {
        load_admission::SleepingModel::Wake
    };
    let mut load_guard = if let Some(request) = request_admission.as_mut().filter(|r| !r.existing_stream_control) {
        match load_admission::acquire_with_status(
            state.load_gate.clone(), state.load_policy.clone(), state.admission.clone(),
            &state.client, &route.backend, &request.alias, true, sleeping_model,
        ).await {
            Ok((guard, was_ready)) => {
                request.was_ready = was_ready;
                guard
            }
            Err(message) => return error(StatusCode::SERVICE_UNAVAILABLE, &message),
        }
    } else { None };
    if let Some(request)=request_admission.as_mut() {
        if let Err(message)=request.mark_forwarded() {return error(StatusCode::SERVICE_UNAVAILABLE,&message);}
    }
    let runtime_inference = runtime_oom::inference(&method, &path);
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
            let inspect_error = (upstream.status() == StatusCode::INTERNAL_SERVER_ERROR
                || runtime_inference && upstream.status().is_server_error())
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
                    let is_load_error = is_generic_load_error(&prefix, &request.alias);
                    if is_load_error && upstream.status() == StatusCode::INTERNAL_SERVER_ERROR {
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
                    if runtime_inference && !is_load_error {
                        if let Ok(value) = serde_json::from_slice::<Value>(&prefix) {
                            if let Some(error) = runtime_oom::diagnose(&state, &route, request, Some(value), false).await {
                                return response.header("x-hstudio-diagnostic-id", &request.diagnostic_id)
                                    .body(Body::from(error.to_string())).unwrap();
                            }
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
            let runtime_error = runtime_inference.then(|| (state.clone(), route));
            let stream = futures_util::stream::unfold(
                (stream, request_admission, false, false),
                move |(mut stream, guard, ended, mut saw_output)| {
                    let runtime_error = runtime_error.clone();
                    async move {
                        if ended { return None; }
                        let chunk = stream.next().await;
                        if let (true, Some((state, route)), Some(request), Some(result)) =
                            (event_stream, runtime_error, guard.as_ref(), chunk.as_ref())
                        {
                            let value = match result {
                                Ok(frame) => runtime_oom::event_payload(frame, !saw_output).map(|value| {
                                    saw_output |= runtime_oom::inference_output(&value);
                                    Some(value)
                                }),
                                Err(error) if error.get_ref().is_some_and(|source| source.is::<reqwest::Error>()) => Some(None),
                                Err(_) => None,
                            };
                            if let Some(value) = value {
                                if let Some(error) = runtime_oom::diagnose(&state, &route, request, value, saw_output).await {
                                    let event = runtime_oom::rewrite_event(result.as_ref().ok(), &error);
                                    return Some((Ok(event), (stream, guard, true, saw_output)));
                                }
                            }
                        }
                        match chunk {
                            Some(Err(error)) if event_stream => {
                                let event=axum::body::Bytes::from(format!("data: {}\n\n",json!({"error":{"message":error.to_string(),"type":"upstream_stream_error"}})));
                                Some((Ok(event),(stream,guard,true,saw_output)))
                            }
                            chunk => chunk.map(|chunk|(chunk,(stream,guard,false,saw_output))),
                        }
                    }
                },
            );
            response.body(Body::from_stream(stream)).unwrap()
        }
        Err(_) => {
            if runtime_inference {
                if let Some(request) = request_admission.as_ref() {
                    if let Some(error) = runtime_oom::diagnose(&state, &route, request, None, false).await {
                        return Response::builder().status(StatusCode::BAD_GATEWAY)
                            .header(header::CONTENT_TYPE, "application/json")
                            .header("x-hstudio-diagnostic-id", &request.diagnostic_id)
                            .body(Body::from(error.to_string())).unwrap();
                    }
                }
            }
            error(StatusCode::BAD_GATEWAY, "Local provider unavailable")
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
    let fallback = format!("The runtime did not report a specific cause. Open Home’s runtime log on the provider device and find diagnostic {} for the loading details.", request.diagnostic_id);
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
            image_api::GENERATIONS_PATH,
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
fn public_model_selected(catalog: &Value, body: &[u8], query: &str) -> bool {
    let parsed = serde_json::from_slice::<Value>(body).ok();
    let body_alias = parsed.as_ref().and_then(|value| value.get("model"));
    if body_alias.is_some_and(|value| !value.is_string()) { return false; }
    let mut aliases = body_alias.and_then(Value::as_str).into_iter().map(str::to_owned).collect::<Vec<_>>();
    aliases.extend(url::form_urlencoded::parse(query.as_bytes()).filter(|(key, _)| key == "model").map(|(_, value)| value.into_owned()));
    let Some(alias) = aliases.first().filter(|alias| !alias.is_empty()) else { return false; };
    aliases.iter().all(|value| value == alias)
        && catalog["data"].as_array().is_some_and(|rows| rows.iter().any(|row| row["id"].as_str() == Some(alias.as_str())))
}
async fn live_catalog(state: &Gateway, route: &GatewayRoute, private: bool) -> Value {
    let mut catalog = if private { route.private_catalog.as_deref().unwrap_or(&route.catalog).clone() } else { route.catalog.as_ref().clone() };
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
                    if let Some(progress)=model_load_progress::get(&state.load_progress,route,entry["id"].as_str().unwrap_or_default(),status) {
                        entry["h_studio"]["runtime"]["loadProgress"]=json!(progress.load_progress);
                        entry["h_studio"]["runtime"]["loadStage"]=json!(progress.load_stage);
                    }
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

    #[tokio::test(flavor="multi_thread", worker_threads=2)]
    async fn private_chat_can_use_hidden_models_without_exposing_them_or_forwarding_owner_credentials() {
        use axum::{extract::Request, routing::any};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, Router::new().fallback(any(|request: Request| async move {
            Json(json!({"ok":true,"privateHeaderForwarded":request.headers().contains_key(PRIVATE_AUTH_HEADER),
                "privateProfileForwarded":request.headers().contains_key(PRIVATE_PROFILE_HEADER)}))
        }))).await.unwrap() });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let public = json!({"object":"list","data":[{"id":"public","name":"Public"}]});
        let all = json!({"object":"list","data":[{"id":"public","h_studio":{"configuration_id":"public-id"}},
            {"id":"private","h_studio":{"configuration_id":"private-id"}}]});
        let api = ApiServer::start(listener, backend.clone(), public.clone()).unwrap();
        *api.route.write().unwrap() = Arc::new(GatewayRoute { backend, backend_epoch:0,
            catalog:Arc::new(public), private_catalog:Some(Arc::new(all)) });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for path in ["/v1/models", "/models"] {
            let catalog: Value = client.get(format!("{endpoint}{path}")).send().await.unwrap().json().await.unwrap();
            assert_eq!(catalog["data"].as_array().unwrap().len(), 1);
            assert_eq!(catalog["data"][0]["id"], "public");
            let private_catalog: Value = client.get(format!("{endpoint}{path}")).headers(api.internal_headers()).send().await.unwrap().json().await.unwrap();
            assert_eq!(private_catalog["data"].as_array().unwrap().len(), 2);
        }
        for body in [json!({"model":"private"}), json!({}), json!({"model":null})] {
            let response = client.post(format!("{endpoint}/v1/chat/completions"))
                .header(PRIVATE_AUTH_HEADER, "forged").json(&body).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        for query in ["model=private", "model=public&model=private"] {
            assert_eq!(client.post(format!("{endpoint}/v1/chat/completions?{query}"))
                .json(&json!({"model":"public"})).send().await.unwrap().status(), StatusCode::NOT_FOUND);
        }
        assert_eq!(client.get(format!("{endpoint}/props?model=private&autoload=false"))
            .send().await.unwrap().status(), StatusCode::NOT_FOUND);
        assert!(client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"public"}))
            .send().await.unwrap().status().is_success());
        let mut headers = api.internal_headers(); headers.insert(PRIVATE_PROFILE_HEADER, "private-id".parse().unwrap());
        let response = client.post(format!("{endpoint}/v1/chat/completions")).headers(headers.clone())
            .json(&json!({"model":"private"})).send().await.unwrap();
        assert!(response.status().is_success());
        let body:Value = response.json().await.unwrap();
        assert_eq!(body["privateHeaderForwarded"], false); assert_eq!(body["privateProfileForwarded"], false);
        headers.insert(PRIVATE_PROFILE_HEADER, "different-config".parse().unwrap());
        assert_eq!(client.post(format!("{endpoint}/v1/chat/completions")).headers(headers)
            .json(&json!({"model":"private"})).send().await.unwrap().status(), StatusCode::NOT_FOUND,
            "stale aliases must not execute another configuration after an alias rename/reuse");
        let stream = admit(&api.admission, "public".into(), false).unwrap();
        let update = api.begin_update(&BTreeSet::new()).unwrap();
        assert_eq!(api.activity_snapshot()["activeRequests"], 1, "visibility changes do not cancel admitted streams");
        drop(update); drop(stream); drop(api); native.abort();
    }

    #[tokio::test(flavor="multi_thread", worker_threads=2)]
    async fn metadata_build_keeps_new_chat_subrequests_running_and_publishes_both_views_atomically() {
        use axum::{extract::Request, routing::any};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, Router::new().fallback(any(|_: Request| async {
            Json(json!({"choices":[{"message":{"content":"continued"}}]}))
        }))).await.unwrap() });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let public = Arc::new(json!({"data":[{"id":"public","h_studio":{"configuration_id":"public-id"}}]}));
        let private = Arc::new(json!({"data":[
            {"id":"public","name":"Before","h_studio":{"configuration_id":"public-id"}},
            {"id":"private","name":"Private","h_studio":{"configuration_id":"private-id"}}
        ]}));
        let api = ApiServer::start(listener, backend.clone(), public.as_ref().clone()).unwrap();
        *api.route.write().unwrap() = Arc::new(GatewayRoute { backend,backend_epoch:0,catalog:public,private_catalog:Some(private.clone()) });
        let active = admit(&api.admission,"public".into(),false).unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut private_headers = api.internal_headers();
        private_headers.insert(PRIVATE_PROFILE_HEADER,"private-id".parse().unwrap());
        for fail in [true,false] {
            let before = api.route.read().unwrap().clone();
            let (started,ready) = std::sync::mpsc::channel();
            let (release,resume) = std::sync::mpsc::channel();
            let publishing = api.clone(); let private = private.clone();
            let build = std::thread::spawn(move || publishing.prepare_metadata_update_with(|| {
                started.send(()).unwrap(); resume.recv_timeout(Duration::from_secs(10)).unwrap();
                if fail { return Err("Injected metadata build failure".into()); }
                let mut next = private.as_ref().clone(); next["data"][0]["name"] = json!("After");
                Ok((Arc::new(json!({"data":[]})),Arc::new(next)))
            }));
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(api.activity_snapshot()["catalogUpdating"],false);
            // This is the next request in an already working tool turn, not
            // merely an existing response body surviving a route change.
            for _ in 0..3 {
                let reply = client.post(format!("{endpoint}/v1/chat/completions"))
                    .headers(private_headers.clone()).json(&json!({"model":"private","messages":[]})).send().await.unwrap();
                assert_eq!(reply.status(),StatusCode::OK,"metadata preparation must never reject a chat subrequest with503");
                assert_eq!(reply.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],"continued");
            }
            assert_eq!(client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"public"}))
                .send().await.unwrap().status(),StatusCode::OK,"old public visibility stays valid until commit");
            let catalog:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
            assert_eq!(catalog["data"].as_array().unwrap().len(),1);
            release.send(()).unwrap();
            let prepared=build.join().unwrap();
            if fail {
                assert!(prepared.is_err());
                assert!(Arc::ptr_eq(&before,&api.route.read().unwrap()),"failed preparation must retain the exact previous route");
            } else { api.publish_metadata_update(prepared.unwrap()).unwrap(); }
        }
        let public:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert!(public["data"].as_array().unwrap().is_empty());
        assert_eq!(client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"public"}))
            .send().await.unwrap().status(),StatusCode::NOT_FOUND);
        assert_eq!(client.post(format!("{endpoint}/v1/chat/completions")).headers(private_headers.clone())
            .json(&json!({"model":"private"})).send().await.unwrap().status(),StatusCode::OK);
        let both:Value=client.get(format!("{endpoint}/v1/models")).headers(private_headers.clone()).send().await.unwrap().json().await.unwrap();
        assert_eq!(both["data"][0]["name"],"After");assert_eq!(both["data"].as_array().unwrap().len(),2);
        let mut wrong=private_headers;wrong.insert(PRIVATE_PROFILE_HEADER,"reused-config-id".parse().unwrap());
        assert_eq!(client.post(format!("{endpoint}/v1/chat/completions")).headers(wrong)
            .json(&json!({"model":"private"})).send().await.unwrap().status(),StatusCode::NOT_FOUND);
        assert!(api.begin_update(&BTreeSet::from(["public".into()])).is_err(),"actual native changes still respect active requests");
        let prepared=api.prepare_metadata_update_with(|| {let route=api.route.read().unwrap();Ok((route.catalog.clone(),route.private_catalog.clone().unwrap()))}).unwrap();
        let file_transaction=api.begin_update(&BTreeSet::new()).unwrap();
        let before=api.route.read().unwrap().clone();
        assert!(api.publish_metadata_update(prepared).is_err(),"metadata cannot bypass a native/file transaction");
        assert!(Arc::ptr_eq(&before,&api.route.read().unwrap()));drop(file_transaction);
        let stale=api.prepare_metadata_update_with(|| {let route=api.route.read().unwrap();Ok((route.catalog.clone(),route.private_catalog.clone().unwrap()))}).unwrap();
        let latest=api.prepare_metadata_update_with(|| {let route=api.route.read().unwrap();Ok((route.catalog.clone(),route.private_catalog.clone().unwrap()))}).unwrap();
        api.publish_metadata_update(latest).unwrap();let before=api.route.read().unwrap().clone();
        assert!(api.publish_metadata_update(stale).is_err(),"a stale publication cannot overwrite a newer route");
        assert!(Arc::ptr_eq(&before,&api.route.read().unwrap()));
        assert_eq!(api.activity_snapshot()["activeRequests"],1);
        drop(active);drop(api);native.abort();
    }

    #[test]
    fn image_generation_reserves_idle_provider_without_cancelling_text() {
        let api = ApiServer::start_empty(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let text = admit(&api.admission, "chat".into(), false).unwrap();
        assert!(api.admit_image().is_err());
        drop(text);
        let image = api.admit_image().unwrap();
        assert!(admit(&api.admission, "chat".into(), false).is_err());
        assert!(api.begin_model_action("chat").is_err());
        assert!(api.begin_update(&BTreeSet::new()).is_err());
        let metadata = api.prepare_metadata_update(&Settings::default()).unwrap();
        api.publish_metadata_update(metadata).expect("a route-only visibility edit need not interrupt an image");
        assert!(api.begin_update(&BTreeSet::new()).is_err());
        drop(image);
        assert!(admit(&api.admission, "chat".into(), false).is_ok());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn image_tool_handoff_preserves_other_requests_and_reloads_text_on_the_next_turn() {
        use axum::routing::{get, post};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let loaded = Arc::new(AtomicBool::new(true));
        let reloads = Arc::new(AtomicUsize::new(0));
        let unloads = Arc::new(AtomicUsize::new(0));
        let finish_other = Arc::new(tokio::sync::Notify::new());
        let catalog = loaded.clone(); let resident = loaded.clone();
        let reload_count = reloads.clone(); let unload_count = unloads.clone();
        let released = loaded.clone(); let finish = finish_other.clone();
        let app = Router::new()
            .route("/models", get(move || { let catalog = catalog.clone(); async move {
                Json(json!({"data":[{"id":"chat","status":{"value":if catalog.load(Ordering::SeqCst){"loaded"}else{"unloaded"}}}]}))
            }}))
            .route("/metrics", get(|| async { "llamacpp:requests_processing 0\nllamacpp:requests_deferred 0" }))
            .route("/models/unload", post(move |Json(body): Json<Value>| {
                let released = released.clone(); let unloads = unload_count.clone(); async move {
                    assert_eq!(body["model"], "chat");
                    unloads.fetch_add(1, Ordering::SeqCst);
                    released.store(false, Ordering::SeqCst);
                    Json(json!({"success":true}))
                }
            }))
            .route("/v1/chat/completions", post(move |Json(body): Json<Value>| {
                let resident = resident.clone(); let reloads = reload_count.clone(); let finish = finish.clone();
                async move {
                    if body["model"] == "chat" && !resident.swap(true, Ordering::SeqCst) {
                        reloads.fetch_add(1, Ordering::SeqCst);
                    }
                    let other = body["model"] == "other";
                    let stream = futures_util::stream::unfold((0, finish), move |(step, finish)| async move {
                        match step {
                            0 => Some((Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"ready\"}}]}\n\n"), (1, finish))),
                            1 => {
                                if other { finish.notified().await; }
                                Some((Ok("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"), (2, finish)))
                            }
                            _ => None,
                        }
                    });
                    Response::builder().header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from_stream(stream)).unwrap()
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let api = ApiServer::start(listener, backend.clone(), json!({"data":[]})).unwrap();
        let logs = Arc::new(Mutex::new(std::collections::VecDeque::new()));
        api.set_runtime_logs(logs.clone());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let completion = |alias: &str| client.post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":alias,"stream":true}));

        let mut other = completion("other").send().await.unwrap().error_for_status().unwrap();
        assert!(other.chunk().await.unwrap().is_some());
        let first = completion("chat").send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
        assert!(first.contains("[DONE]"));
        assert!(api.admit_image().is_err(), "an unrelated HTTP stream must block memory reclamation even if native telemetry says idle");
        assert_eq!(unloads.load(Ordering::SeqCst), 0);
        finish_other.notify_one();
        assert!(other.text().await.unwrap().contains("[DONE]"));

        let image = api.admit_image().expect("consuming the full text response releases its admission before the image tool");
        assert!(crate::provider_control::release_for_image(&backend).await.unwrap());
        assert!(!loaded.load(Ordering::SeqCst));
        assert_eq!(completion("chat").send().await.unwrap().status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reloads.load(Ordering::SeqCst), 0, "new text cannot race the image job");
        drop(image);
        let next = completion("chat").send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
        assert!(next.contains("ready"));
        assert_eq!(reloads.load(Ordering::SeqCst), 1);
        assert_eq!(unloads.load(Ordering::SeqCst), 1);
        assert!(logs.lock().unwrap().iter().all(|entry| entry.level != "error" && entry.level != "warning"),
            "an expected memory handoff must not create provider failure diagnostics");
        drop(api);
        native.abort();
        let _ = native.await;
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
        let request = admit(&admission, "coder".into(), false).unwrap();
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
        let stream = admit(&server.admission, "a".into(), false).unwrap();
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
        assert!(admit(&server.admission, "b".into(), false).is_err());
        assert_eq!(server.activity_snapshot()["activeRequests"], 1);
        drop(update);
        drop(stream);
        let wildcard = admit(&server.admission, "*".into(), false).unwrap();
        assert!(server.begin_update(&BTreeSet::from(["b".into()])).is_err());
        drop(wildcard);
        assert!(server.begin_update(&BTreeSet::from(["b".into()])).is_ok());
    }
    #[test]
    fn manual_model_controls_preserve_other_streams_and_reject_busy_unload() {
        let server=ApiServer::start_empty(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let running=admit(&server.admission, "one".into(), false).unwrap();
        assert!(server.begin_model_action("one").is_err());
        let action=server.begin_model_action("two").unwrap();
        assert!(admit(&server.admission, "two".into(), false).is_err());
        assert!(admit(&server.admission, "*".into(), false).is_err());
        let other=admit(&server.admission, "one".into(), false).unwrap();
        assert!(server.begin_update(&BTreeSet::new()).is_err());
        assert_eq!(server.activity_snapshot()["transitioningAliases"],json!(["two"]));
        drop(other);drop(running);
        assert!(server.activity_snapshot()["lastRequestFinishedAt"]["one"].is_string());
        drop(action);
        assert!(admit(&server.admission, "two".into(), false).is_ok());
        let unknown=admit(&server.admission, "*".into(), false).unwrap();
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
