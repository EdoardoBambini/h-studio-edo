//! Shared runner lifecycle and framed control protocol. OS modules authenticate
//! peers and register the same headless owner with their service manager.
use super::{settings_for_write, CoreState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub(crate) const IPC_VERSION: u32 = 1;
pub(crate) const REQUEST_LIMIT: usize = 2 * 1024 * 1024;
// A complete persisted chat may occupy 8 MiB before its protocol envelope.
pub(crate) const RESPONSE_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) version: u32,
    pub(crate) method: String,
    pub(crate) params: Value,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub(crate) version: u32,
    pub(crate) result: Option<Value>,
    pub(crate) error: Option<String>,
}

pub(crate) async fn read_frame<S: AsyncRead + Unpin>(
    stream: &mut S,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let size = stream.read_u32().await.map_err(|e| e.to_string())? as usize;
    if size == 0 || size > limit {
        return Err("The service control message exceeds its size limit".into());
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}
pub(crate) async fn write_frame<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
    limit: usize,
) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err("The service control response exceeds its size limit".into());
    }
    stream
        .write_u32(bytes.len() as u32)
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(bytes).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}
pub(crate) fn string_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing service parameter: {key}"))
}
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}
#[derive(Clone)]
pub(crate) struct ControlState {
    pub(crate) core: CoreState,
    pub(crate) desired: Arc<AtomicBool>,
    pub(crate) shutting_down: Arc<AtomicBool>,
    pub(crate) exit_after_reply: Arc<tokio::sync::Notify>,
    pub(crate) runner_gate: Arc<tokio::sync::Mutex<()>>,
    chat: Arc<tokio::sync::OnceCell<Arc<crate::chat_remote::ChatRemote>>>,
    chat_gate: Arc<tokio::sync::Mutex<()>>,
}
impl ControlState {
    pub(crate) fn new(core: CoreState, desired: bool) -> Self {
        Self {
            core,
            desired: Arc::new(AtomicBool::new(desired)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            exit_after_reply: Arc::new(tokio::sync::Notify::new()),
            runner_gate: Arc::new(tokio::sync::Mutex::new(())),
            chat: Arc::new(tokio::sync::OnceCell::new()),
            chat_gate: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
    pub(crate) async fn chat(&self) -> Result<Arc<crate::chat_remote::ChatRemote>, String> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("The provider service is shutting down".into());
        }
        self.chat.get_or_try_init(|| async {
            let data = self.core.data_dir.clone();
            let manager = blocking(move || crate::agent::AgentManager::new(&data)).await?;
            crate::chat_remote::ChatRemote::new_headless(self.core.clone(), Arc::new(manager))
        }).await.cloned()
    }
    pub(crate) async fn reconcile_chat(&self) -> Result<(), String> {
        let _operation = self.chat_gate.lock().await;
        if self.shutting_down.load(Ordering::Acquire) { return Ok(()); }
        self.chat().await?.reconcile().await
    }
    pub(crate) async fn shutdown_chat(&self) {
        let _operation = self.chat_gate.lock().await;
        if let Some(chat) = self.chat.get() {
            chat.stop_local().await;
            if chat.manager().prepare_close(Duration::from_secs(8)).await.is_err() {
                self.core.log("warning", "Remote chat operations were cancelled but did not finish within the service shutdown timeout".into());
            }
        }
    }
    pub(crate) async fn runner_action(&self, requested: Option<bool>) -> Result<(), String> {
        // The desired flag and its process action form one transaction.
        // A retry queued before Stop must re-read desired after Stop finishes.
        let _operation = self.runner_gate.lock().await;
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("The headless service is shutting down".into());
        }
        // Safety stops latch off automatic restarts. Restarting immediately
        // would load the same oversized model after an external harness retries.
        // Only an explicit Start runner request may clear this condition.
        if requested.is_none() && self.core.memory_safety_blocked() {
            self.desired.store(false, Ordering::Release);
            return Ok(());
        }
        if let Some(desired) = requested {
            self.desired.store(desired, Ordering::Release);
        }
        let start = self.desired.load(Ordering::Acquire);
        if (start && self.core.is_runner_running()) || (requested.is_none() && !start) {
            return Ok(());
        }
        let core = self.core.clone();
        blocking(move || {
            if start {
                core.start_runner()
            } else {
                core.stop_runner()
            }
        })
        .await
    }
    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.shutting_down.store(true, Ordering::Release);
        self.desired.store(false, Ordering::Release);
        self.shutdown_chat().await;
        let _operation = self.runner_gate.lock().await;
        let core = self.core.clone();
        blocking(move || core.stop_runner()).await
    }
}
pub(crate) async fn dispatch(control: ControlState, request: Request) -> Result<Value, String> {
    if control.shutting_down.load(Ordering::Acquire) {
        return Err("The headless service is shutting down".into());
    }
    let state = control.core.clone();
    if request.version != IPC_VERSION {
        return Err("Unsupported service control protocol version".into());
    }
    if !request.params.is_object() {
        return Err("Service parameters must be an object".into());
    }
    match request.method.as_str() {
        "ping" => Ok(json!({"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id()})),
        "get_settings" => {
            serde_json::to_value(state.settings_snapshot()?).map_err(|e| e.to_string())
        }
        "save_settings" => {
            let settings = settings_for_write(
                request
                    .params
                    .get("settings")
                    .cloned()
                    .ok_or("Missing settings")?,
            )?;
            let owner = state.clone();
            let saved = blocking(move || owner.persist_settings(settings)).await?;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            if let Err(error) = control.reconcile_chat().await { state.log("error", error); }
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }
        "dismiss_runner_error" => {
            let expected = string_param(&request.params, "expected")?.to_owned();
            blocking(move || state.clear_runner_error(&expected)).await?;
            Ok(Value::Null)
        }
        "get_snapshot" => {
            let mut snapshot = state.snapshot().await?;
            // An owned service remains stoppable while its engine is
            // starting or being recovered after an unexpected failure.
            // Keep Stop available until the owned tree is confirmed stopped,
            // including retries after a failed protective termination.
            snapshot["runner"]["active"] = json!(snapshot["runner"]["safetyStopped"] != true);
            Ok(snapshot)
        }
        "get_runner_status" => {
            let mut status = state.runner_status().await;
            let safety_stopped = !status.active && state.memory_safety_blocked();
            if status.phase == crate::tray::Phase::Stopped && !safety_stopped {
                status.phase = crate::tray::Phase::Starting;
            }
            status.active = !safety_stopped;
            serde_json::to_value(status).map_err(|error| error.to_string())
        }
        "scan_models" => {
            serde_json::to_value(blocking(move || state.scan()).await?).map_err(|e| e.to_string())
        }
        "start_runner" => {
            if !state.is_runner_running() {
                control.runner_action(Some(true)).await?;
            }
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            Ok(Value::Null)
        }
        "stop_runner" => {
            let result = control.shutdown().await;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            result.map(|()| Value::Null)
        }
        "agent_command" | "agent_events" | "chat_remote_status" | "set_chat_remote_enabled"
        | "chat_remote_pairing" | "chat_remote_revoke" => {
            let chat = control.chat().await?;
            crate::chat_remote::dispatch_control(&chat, &request.method, request.params).await
        }
        "get_remote_access" => {
            serde_json::to_value(crate::remote::status(&state).await).map_err(|e| e.to_string())
        }
        "get_lan_access" => {
            serde_json::to_value(crate::remote::lan_status(&state).await).map_err(|e| e.to_string())
        }
        "check_remote_access" => serde_json::to_value(
            crate::remote::check(&state, string_param(&request.params, "transport")?).await?,
        )
        .map_err(|e| e.to_string()),
        "inspect_repository_file" => {
            crate::downloads::inspect_repository_file(
                &state.client,
                string_param(&request.params, "repo")?,
                string_param(&request.params, "file")?,
                string_param(&request.params, "revision")?,
            )
            .await
        }
        "list_api_keys" => serde_json::to_value(crate::api_keys::list_for(
            &state.data_dir,
            serde_json::from_value(request.params["scope"].clone())
                .map_err(|_| "Invalid API key scope")?,
        )?)
        .map_err(|e| e.to_string()),
        "issue_api_key" => serde_json::to_value(crate::api_keys::issue(
            &state.data_dir,
            serde_json::from_value(request.params["scope"].clone())
                .map_err(|_| "Invalid API key scope")?,
            string_param(&request.params, "name")?.to_string(),
            request
                .params
                .get("id")
                .and_then(Value::as_str)
                .map(String::from),
        )?)
        .map_err(|e| e.to_string()),
        "revoke_api_key" => {
            crate::api_keys::revoke(
                &state.data_dir,
                serde_json::from_value(request.params["scope"].clone())
                    .map_err(|_| "Invalid API key scope")?,
                string_param(&request.params, "id")?,
            )?;
            Ok(Value::Null)
        }
        "search_models" => {
            crate::downloads::search(
                &state.client,
                string_param(&request.params, "query")?,
                request.params.get("cursor").and_then(Value::as_str),
            )
            .await
        }
        "list_repository_files" => {
            let repo = string_param(&request.params, "repo")?;
            let mut files =
                crate::downloads::repository(&state.client, repo, None).await?["files"].clone();
            let settings = state.settings_snapshot()?;
            let models = state
                .library
                .lock()
                .map_err(|_| "Library state unavailable")?
                .clone();
            crate::library::annotate_downloads(
                &mut files,
                &models,
                Path::new(&settings.download_directory),
                repo,
            );
            Ok(files)
        }
        "start_download" => {
            let directory = state.settings_snapshot()?.download_directory;
            if directory.is_empty() {
                return Err("Choose a download folder in Settings first".into());
            }
            let local_models = state
                .library
                .lock()
                .map_err(|_| "Library state unavailable")?
                .clone();
            let job = crate::downloads::start(
                state.downloads.clone(),
                state.client.clone(),
                PathBuf::from(directory),
                string_param(&request.params, "repo")?.into(),
                string_param(&request.params, "file")?.into(),
                string_param(&request.params, "revision")?.into(),
                local_models,
            )
            .await?;
            serde_json::to_value(job).map_err(|e| e.to_string())
        }
        "cancel_download" => {
            let id = string_param(&request.params, "id")?;
            state.downloads.pause(id).await?;
            Ok(Value::Null)
        }
        _ => Err("Unknown service control operation".into()),
    }
}
#[cfg(unix)]
pub(crate) async fn serve_client<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    state: ControlState,
) -> Result<(), String> {
    let bytes = tokio::time::timeout(
        Duration::from_secs(5),
        read_frame(&mut stream, REQUEST_LIMIT),
    )
    .await
    .map_err(|_| "The service request was not received in time")??;
    let mut stop_request = false;
    let result = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => {
            stop_request = request.method == "stop_runner";
            match tokio::time::timeout(REQUEST_TIMEOUT, dispatch(state.clone(), request)).await {
                Ok(result) => result,
                Err(_) => {
                    Err("The service operation timed out; check Activity before retrying".into())
                }
            }
        }
        Err(error) => Err(format!("Invalid service request: {error}")),
    };
    let reply = match result {
        Ok(value) => Reply {
            version: IPC_VERSION,
            result: Some(value),
            error: None,
        },
        Err(error) => Reply {
            version: IPC_VERSION,
            result: None,
            error: Some(error),
        },
    };
    let bytes = serde_json::to_vec(&reply).map_err(|e| e.to_string())?;
    let written = tokio::time::timeout(
        Duration::from_secs(5),
        write_frame(&mut stream, &bytes, RESPONSE_LIMIT),
    )
    .await
    .map_err(|_| "The service reply was not received in time".to_string())
    .and_then(|result| result);
    // Flush the Stop reply before the main loop drops its listener/runtime.
    // A disconnected requester must not prevent the requested shutdown.
    if stop_request && state.shutting_down.load(Ordering::Acquire) {
        state.exit_after_reply.notify_one();
    }
    written
}
#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct Arguments {
    pub(crate) data_dir: std::path::PathBuf,
    pub(crate) resources: std::path::PathBuf,
}
#[cfg(unix)]
pub(crate) fn arguments(values: Vec<String>) -> Result<Arguments, String> {
    let mut data_dir = None;
    let mut resources = None;
    let mut args = values.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--headless" => {}
            "--data-dir" if data_dir.is_none() => {
                data_dir = args.next().map(std::path::PathBuf::from)
            }
            "--resources" if resources.is_none() => {
                resources = args.next().map(std::path::PathBuf::from)
            }
            _ => {
                return Err(format!(
                    "Unknown or duplicate headless argument: {argument}"
                ))
            }
        }
    }
    let data_dir = data_dir.ok_or("Headless mode requires --data-dir /absolute/path")?;
    let resources = resources.ok_or("Headless mode requires --resources /absolute/path")?;
    if !data_dir.is_absolute() || !resources.is_absolute() {
        return Err("Headless data and resource paths must be absolute".into());
    }
    Ok(Arguments {
        data_dir,
        resources,
    })
}

pub(crate) fn start_supervisor(supervisor: ControlState) {
    let scan = supervisor.core.clone();
    tokio::spawn(async move { let _ = blocking(move || scan.scan()).await; });
    tokio::spawn(async move {
        let mut retry = 5u64;
        let mut next_retry = tokio::time::Instant::now();
        let mut last_network_error = None;
        let mut last_chat_error = None;
        loop {
            if supervisor.shutting_down.load(Ordering::Acquire) { break; }
            // Chat and its durable pairings belong to the service, even while
            // inference is starting or recovering. A late network must not
            // require opening the desktop app to start sharing.
            let chat_error = supervisor.reconcile_chat().await.err();
            if chat_error != last_chat_error {
                if let Some(error) = &chat_error { supervisor.core.log("error", format!("Remote chat: {error}")); }
                last_chat_error = chat_error;
            }
            if supervisor.desired.load(Ordering::Acquire)
                && tokio::time::Instant::now() >= next_retry
                && supervisor.core.runner_transition.load(Ordering::Acquire) == 0
                && !supervisor.core.is_runner_running()
            {
                match supervisor.runner_action(None).await {
                    Err(error) => {
                        supervisor.core.log("error", format!("Provider start failed: {error}. Automatic retry in {retry}s; Stop provider cancels retries."));
                        next_retry = tokio::time::Instant::now() + Duration::from_secs(retry);
                        retry = (retry * 2).min(60);
                    }
                    Ok(()) => { retry = 5; next_retry = tokio::time::Instant::now(); }
                }
            }
            if supervisor.shutting_down.load(Ordering::Acquire) { break; }
            let network_error = crate::remote::sync(&supervisor.core).await.err();
            if network_error != last_network_error {
                if let Some(error) = &network_error { supervisor.core.log("error", error.clone()); }
                last_network_error = network_error;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[tokio::test]
    async fn boot_chat_retries_after_a_busy_port_and_never_restarts_after_shutdown() {
        let _network = crate::remote::TEST_GATEWAY_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!("llama-deck-boot-chat-{}", uuid::Uuid::new_v4()));
        let resources = root.join("resources");
        std::fs::create_dir_all(resources.join("chat")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(resources.join("chat/index.html"), "<!doctype html><title>Chat</title>").unwrap();
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupied.local_addr().unwrap().port();
        let mut settings = crate::settings::Settings::default();
        settings.download_directory = root.join("models").to_string_lossy().into();
        settings.model_directories = vec![settings.download_directory.clone()];
        settings.runner_before_login = true;
        settings.remote_chat.enabled = true;
        settings.remote_chat.tailscale_enabled = true;
        settings.remote_chat.port = port;
        crate::settings::save(&root.join("data/settings.json"), &settings).unwrap();
        let core = CoreState::new(root.join("data"), resources).unwrap();
        let control = ControlState::new(core, false);
        start_supervisor(control.clone());
        let timeout = tokio::time::Instant::now() + Duration::from_secs(6);
        loop {
            if control.chat.get().is_some() { break; }
            assert!(tokio::time::Instant::now() < timeout, "headless chat was never initialized");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let chat = control.chat().await.unwrap();
        loop {
            let initial = crate::chat_remote::dispatch_control(&chat, "chat_remote_status", json!({})).await.unwrap();
            assert_eq!(initial["running"], false);
            if initial["error"].as_str().is_some_and(|message| message.contains("Cannot open remote chat")) { break; }
            assert!(tokio::time::Instant::now() < timeout, "occupied port was never detected");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!control.core.is_runner_running());
        drop(occupied);
        loop {
            let status = crate::chat_remote::dispatch_control(&chat, "chat_remote_status", json!({})).await.unwrap();
            if status["running"] == true { break; }
            assert!(tokio::time::Instant::now() < timeout, "chat did not recover after its port became available: {status}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        control.shutdown().await.unwrap();
        control.reconcile_chat().await.unwrap();
        assert!(control.chat().await.err().unwrap().contains("shutting down"));
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
}
