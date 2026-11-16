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
pub(crate) const ATTACHMENT_REQUEST_LIMIT: usize = crate::agent_attachments::ATTACHMENT_REQUEST_LIMIT;
const SETTINGS_REQUEST_LIMIT: usize = crate::settings::SETTINGS_FILE_LIMIT + 64 * 1024;
pub(crate) const MAX_REQUEST_LIMIT: usize = if ATTACHMENT_REQUEST_LIMIT > SETTINGS_REQUEST_LIMIT { ATTACHMENT_REQUEST_LIMIT } else { SETTINGS_REQUEST_LIMIT };
// A complete settings snapshot can occupy 16 MiB before its protocol envelope.
pub(crate) const RESPONSE_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) version: u32,
    pub(crate) method: String,
    pub(crate) params: Value,
}
impl Request {
    pub(crate) fn size_limit(&self) -> usize {
        if self.method == "save_settings" {
            SETTINGS_REQUEST_LIMIT
        } else if self.method == "agent_command" && self.params["command"] == "agent_send" {
            ATTACHMENT_REQUEST_LIMIT
        } else {
            REQUEST_LIMIT
        }
    }
}
pub(crate) fn decode_request(bytes: &[u8]) -> Result<Request, String> {
    let request: Request = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid service request: {error}"))?;
    if bytes.len() > request.size_limit() {
        return Err("The service control message exceeds its size limit".into());
    }
    Ok(request)
}

#[cfg(test)]
mod configuration_frame_tests {
    use super::*;
    #[test]
    fn large_settings_fit_the_transport_without_relaxing_other_operation_limits() {
        let mut request = Request { version: IPC_VERSION, method: "save_settings".into(), params: json!({"settings":"x".repeat(REQUEST_LIMIT)}) };
        let bytes = serde_json::to_vec(&request).unwrap();
        assert!(bytes.len() > REQUEST_LIMIT);
        assert!(bytes.len() <= MAX_REQUEST_LIMIT);
        assert!(decode_request(&bytes).is_ok());
        request.method = "get_snapshot".into();
        assert!(decode_request(&serde_json::to_vec(&request).unwrap()).err().unwrap().contains("size limit"));
    }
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
            let preserve = request.params["preserveModelConfigurations"].as_bool().unwrap_or(false);
            let configuration_id = request.params["configurationId"].as_str().map(String::from);
            let owner = state.clone();
            let saved = blocking(move || owner.persist_settings_with_intent(settings, preserve, configuration_id.as_deref())).await?;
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
        "boot_access" => {
            let settings = state.settings_snapshot()?;
            let storage_only = request.params["storageOnly"].as_bool().unwrap_or(false);
            blocking(move || {
                let projects = if storage_only { vec![] } else { crate::boot_diagnostics::configured_project_directories(&state.data_dir) };
                let report = if storage_only {
                    crate::boot_diagnostics::current_access(&state.data_dir, &settings, Some(""), projects)
                } else {
                    crate::boot_diagnostics::startup_access(&state.data_dir, &settings, projects)
                };
                serde_json::to_value(report).map_err(|error| error.to_string())
            }).await
        }
        "get_snapshot" => {
            let mut snapshot = state.snapshot().await?;
            // An owned service remains stoppable while its engine is
            // starting or being recovered after an unexpected failure.
            let retrying = control.desired.load(Ordering::Acquire);
            snapshot["runner"]["active"] = json!(snapshot["runner"]["active"] == true || retrying);
            Ok(snapshot)
        }
        "get_runner_status" => {
            let mut status = state.runner_status().await;
            let retrying = control.desired.load(Ordering::Acquire);
            if status.phase == crate::tray::Phase::Stopped && retrying {
                status.phase = crate::tray::Phase::Starting;
            }
            status.active |= retrying;
            serde_json::to_value(status).map_err(|error| error.to_string())
        }
        "runtime_devices" => {
            serde_json::to_value(blocking(move || state.inference_devices()).await?)
                .map_err(|error| error.to_string())
        }
        "scan_models" => {
            serde_json::to_value(blocking(move || state.scan()).await?).map_err(|e| e.to_string())
        }
        "delete_model" => {
            let id = string_param(&request.params, "id")?.to_owned();
            let size = request.params["expectedSizeBytes"].as_u64().ok_or("Missing expected model size")?;
            let modified = request.params["expectedModifiedAt"].as_str().map(String::from);
            // The core transaction coordinates affected aliases with inference;
            // unrelated files remain manageable while the provider is online.
            let _operation = control.runner_gate.lock().await;
            blocking(move || {
                // GUI downloads and imported files can appear after the owner's
                // startup scan. Refresh before checking the confirmed fingerprint.
                state.scan()?;
                state.delete_model_files(&id, size, modified)
            }).await
        }
        "remove_image_model" => {
            let id = string_param(&request.params, "id")?.to_owned();
            let _operation = control.runner_gate.lock().await;
            serde_json::to_value(blocking(move || state.delete_image_model_files(&id)).await?).map_err(|error| error.to_string())
        }
        "provider_models" => crate::provider_control::models(&state).await,
        "load_provider_model" | "unload_provider_model" => {
            let alias=string_param(&request.params,"alias")?.to_owned();
            let _operation=control.runner_gate.lock().await;
            crate::provider_control::change(state,alias,request.method=="load_provider_model").await?;
            Ok(Value::Null)
        }
        "start_runner" => {
            control.runner_action(Some(true)).await?;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            Ok(Value::Null)
        }
        "stop_runner" => {
            // Inference and hChat share one owner in both modes. Stopping the
            // local engine must not cancel external-model turns or close chat
            // sharing. Explicit shutdown_owner/desktop Quit drain that owner.
            let result = control.runner_action(Some(false)).await;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            result.map(|()| Value::Null)
        }
        "shutdown_owner" => {
            if request.params["requireIdle"].as_bool().unwrap_or(false) {
                // Admission closes under the same gate that checks runs/writes.
                // A mode switch cannot cancel a still-working external chat.
                control.chat().await?.manager().prepare_service_handoff()?;
            }
            control.shutdown().await?;
            if let Err(error) = crate::remote::sync(&state).await { state.log("error", error); }
            Ok(Value::Null)
        }
        "agent_command" | "agent_events" | "chat_remote_status" | "set_chat_remote_enabled"
        | "chat_remote_pairing" | "chat_remote_revoke" => {
            let chat = control.chat().await?;
            crate::chat_remote::dispatch_control(&chat, &request.method, request.params).await
        }
        "get_lan_access" => {
            serde_json::to_value(crate::remote::lan_status(&state).await).map_err(|e| e.to_string())
        }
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
            crate::downloads::search_scoped(
                &state.client,
                string_param(&request.params, "query")?,
                request.params.get("cursor").and_then(Value::as_str),
                request.params.get("scope").and_then(Value::as_str),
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
        read_frame(&mut stream, MAX_REQUEST_LIMIT),
    )
    .await
    .map_err(|_| "The service request was not received in time")??;
    let mut stop_request = false;
    let result = match decode_request(&bytes) {
        Ok(request) => {
            stop_request = matches!(request.method.as_str(), "stop_runner" | "shutdown_owner");
            match tokio::time::timeout(REQUEST_TIMEOUT, dispatch(state.clone(), request)).await {
                Ok(result) => result,
                Err(_) => {
                    Err("The service operation timed out; check the runtime log in Home before retrying".into())
                }
            }
        }
        Err(error) => Err(error),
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
    async fn idle_owner_deletes_a_new_model_without_overwriting_desktop_download_history() {
        use crate::downloads::{DownloadJob, Downloads};
        let root = std::env::temp_dir().join(format!("h-studio-owner-delete-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let owner = CoreState::new(data.clone(), root.join("resources")).unwrap();
        let mut settings = owner.settings_snapshot().unwrap();
        settings.model_directories = vec![models.to_string_lossy().into()];
        settings.download_directory = models.to_string_lossy().into();
        settings.runner_before_login = true;
        owner.persist_settings(settings).unwrap();
        assert!(owner.scan().unwrap().is_empty());
        // The file arrives after the service's initial scan, through the GUI.
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        std::fs::write(models.join("new.gguf"), &header).unwrap();
        let mut desktop = CoreState::new(data.clone(), root.join("resources")).unwrap();
        desktop.downloads = Arc::new(Downloads::load(&data).unwrap());
        let model = desktop.scan().unwrap().remove(0);
        let finished = DownloadJob {id:"finished".into(),repo:"owner/model".into(),file:"new.gguf".into(),revision:"1".repeat(40),source_url:None,marketplace_source_id:Some("huggingface".into()),destination:model.path.clone(),status:"completed".into(),downloaded_bytes:header.len() as u64,total_bytes:header.len() as u64,bytes_per_second:0.0,component:None,verification:None,sha256:"a".repeat(64),error:None};
        let pending = DownloadJob {id:"pending".into(),file:"other.gguf".into(),destination:models.join("other.gguf").to_string_lossy().into(),status:"paused".into(),downloaded_bytes:7,..finished.clone()};
        desktop.downloads.jobs.lock().unwrap().insert(finished.id.clone(), finished.clone());
        desktop.downloads.jobs.lock().unwrap().insert(pending.id.clone(), pending.clone());
        desktop.downloads.persist().unwrap();
        let journal = std::fs::read(data.join("downloads.json")).unwrap();
        let control = ControlState::new(owner, false);
        let _files = desktop.downloads.file_gate.lock().await;
        let downloads = desktop.model_deletion_downloads(&model.id).unwrap();
        let request = |size| Request {version:IPC_VERSION,method:"delete_model".into(),params:json!({"id":model.id,"expectedSizeBytes":size,"expectedModifiedAt":model.modified_at})};
        assert!(dispatch(control.clone(), request(model.size_bytes + 1)).await.unwrap_err().contains("changed"));
        assert!(std::path::Path::new(&model.path).is_file());
        let result = dispatch(control, request(model.size_bytes)).await.unwrap();
        assert!(!std::path::Path::new(&model.path).exists());
        assert_eq!(std::fs::read(data.join("downloads.json")).unwrap(), journal,
            "The service must not replace the GUI's download journal");
        desktop.finish_model_deletion(result, &downloads).unwrap();
        let jobs = desktop.downloads.jobs.lock().unwrap();
        assert!(!jobs.contains_key("finished"));
        assert_eq!(serde_json::to_value(jobs.get("pending").unwrap()).unwrap(), serde_json::to_value(pending).unwrap());
        drop(jobs);
        let saved: Value = serde_json::from_slice(&std::fs::read(data.join("downloads.json")).unwrap()).unwrap();
        assert_eq!(saved["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(saved["jobs"][0]["job"]["id"], "pending");
        assert_eq!(saved["jobs"][0]["job"]["downloadedBytes"], 7);
        drop(_files);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn boot_provider_can_stop_inference_and_complete_external_chat_on_the_same_owner() {
        provider_stop_preserves_external_chat(true).await;
    }
    #[tokio::test]
    async fn ordinary_provider_can_stop_inference_and_complete_external_chat_on_the_same_owner() {
        provider_stop_preserves_external_chat(false).await;
    }
    async fn provider_stop_preserves_external_chat(before_login: bool) {
        use axum::{http::header, routing::post, Router};
        let _network = crate::remote::TEST_GATEWAY_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!("h-studio-idle-owner-{}", uuid::Uuid::new_v4()));
        let core = CoreState::new(root.clone(), root.join("resources")).unwrap();
        let mut settings = core.settings_snapshot().unwrap();
        settings.api_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        settings.runner_before_login = before_login;
        core.persist_settings(settings).unwrap();
        let control = ControlState::new(core, true);
        let call = |method: &str, params| Request {version:IPC_VERSION, method:method.into(), params};
        dispatch(control.clone(), call("stop_runner", json!({}))).await.unwrap();
        assert!(!control.desired.load(Ordering::Acquire));
        assert!(!control.shutting_down.load(Ordering::Acquire));
        for _ in 0..3 { control.runner_action(None).await.unwrap(); }
        assert!(!control.core.is_runner_running());
        let status = dispatch(control.clone(), call("get_runner_status", json!({}))).await.unwrap();
        assert_eq!(status["active"], false);
        assert_eq!(status["phase"], "stopped");
        let snapshot = dispatch(control.clone(), call("get_snapshot", json!({}))).await.unwrap();
        assert_eq!(snapshot["runner"]["active"], false);
        let delete = dispatch(control.clone(), call("delete_model", json!({"id":"not-a-model","expectedSizeBytes":0}))).await.unwrap_err();
        assert!(!delete.contains("Stop the provider"), "An idle owner must allow guarded model management: {delete}");
        let chat = control.chat().await.unwrap();
        assert!(Arc::ptr_eq(&chat, &control.chat().await.unwrap()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let mock = Router::new().route("/v1/chat/completions", post(|| async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            ([(header::CONTENT_TYPE, "text/event-stream")], concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"External reply while provider is off\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":6}}\n\n",
                "data: [DONE]\n\n"
            ))
        }));
        let mock_task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap(); });
        let command = |command: &str, args| call("agent_command", json!({"command":command,"args":args}));
        let model = dispatch(control.clone(), command("agent_save_external_model", json!({"model":{
            "providerId":"idle-fixture", "providerName":"Fixture", "baseUrl":endpoint,
            "modelId":"fixture", "displayName":"Fixture", "contextTokens":4096
        }}))).await.unwrap();
        let session = dispatch(control.clone(), command("agent_create", json!({"projectDirectory":"","profileAlias":"","externalModelId":model["id"]}))).await.unwrap();
        let id = session["id"].as_str().unwrap();
        dispatch(control.clone(), command("agent_send", json!({"id":id,"text":"Say hello"}))).await.unwrap();
        assert_eq!(chat.manager().get(id).unwrap().status, "running");
        let switch_error = dispatch(control.clone(), call("shutdown_owner", json!({"requireIdle":true}))).await.unwrap_err();
        assert!(switch_error.contains("chat operations"));
        assert!(!control.shutting_down.load(Ordering::Acquire));
        dispatch(control.clone(), call("stop_runner", json!({}))).await.unwrap();
        assert_eq!(chat.manager().get(id).unwrap().status, "running", "Stopping inference must not cancel an external turn");
        tokio::time::timeout(Duration::from_secs(6), async {
            while chat.manager().get(id).unwrap().status == "running" { tokio::time::sleep(Duration::from_millis(20)).await; }
        }).await.unwrap();
        let completed = chat.manager().get(id).unwrap();
        assert_eq!(completed.status, "idle", "{:?}", completed.last_error);
        assert!(completed.messages.iter().any(|message| message.content == "External reply while provider is off"));
        assert!(!control.desired.load(Ordering::Acquire));
        assert!(!control.core.is_runner_running());
        // Start with no exposures is healthy and needs no model runtime.
        dispatch(control.clone(), call("start_runner", json!({}))).await.unwrap();
        assert!(control.core.is_runner_running());
        assert!(control.desired.load(Ordering::Acquire));
        dispatch(control.clone(), call("stop_runner", json!({}))).await.unwrap();
        control.runner_action(None).await.unwrap();
        assert!(!control.desired.load(Ordering::Acquire));
        assert!(Arc::ptr_eq(&chat, &control.chat().await.unwrap()));
        dispatch(control.clone(), call("shutdown_owner", json!({"requireIdle":true}))).await.unwrap();
        assert!(control.chat().await.is_err());
        mock_task.abort();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn boot_chat_retries_after_a_busy_port_and_never_restarts_after_shutdown() {
        let _network = crate::remote::TEST_GATEWAY_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!("h-studio-boot-chat-{}", uuid::Uuid::new_v4()));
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
