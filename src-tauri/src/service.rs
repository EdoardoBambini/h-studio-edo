//! Private, same-user control channel for Llama Deck's own headless process.
//! The inference API never exposes this channel or administrator operations.
use crate::CoreState;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
#[cfg(unix)]
use serde_json::json;
use serde_json::Value;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
const IPC_VERSION: u32 = 1;
#[cfg(unix)]
const REQUEST_LIMIT: usize = 2 * 1024 * 1024;
#[cfg(unix)]
const RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
#[cfg(unix)]
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
#[cfg(target_os = "linux")]
const SERVICE_WARNING: &str = "Keep this app binary, its runtime resources and model folders at their configured paths. Stop the runner before rebuilding source. An encrypted system disk still requires its boot passphrase.";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemServiceStatus {
    pub supported: bool,
    /// Whether this platform uses an installed operating-system runner service.
    pub setup_required: bool,
    /// Installation includes the scoped controls needed for ordinary operation.
    pub control_ready: bool,
    pub installed: bool,
    pub enabled: bool,
    pub active: bool,
    pub mode: String,
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

pub struct RemovalError {
    pub message: String,
    pub restore_login: bool,
}

pub fn daemon_available(data_dir: &Path) -> bool {
    #[cfg(unix)]
    {
        unix::daemon_available(data_dir)
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        false
    }
}

pub async fn forward<T: DeserializeOwned>(
    data_dir: &Path,
    method: &str,
    params: Value,
) -> Option<Result<T, String>> {
    #[cfg(unix)]
    {
        unix::forward(data_dir, method, params).await
    }
    #[cfg(not(unix))]
    {
        let _ = (data_dir, method, params);
        None
    }
}

/// Start the single runner, using its configured system unit when installed.
pub async fn start(state: CoreState) -> Result<(), String> {
    if state
        .gui_service_uncertain
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err("The previous service operation could not be confirmed. Check runner setup in the app before starting it.".into());
    }
    if state.is_runner_running() {
        return Ok(());
    }
    if let Some(result) = forward(&state.data_dir, "start_runner", serde_json::json!({})).await {
        return result;
    }
    #[cfg(target_os = "linux")]
    {
        let status = linux::system_status(&state.data_dir).await;
        if status.setup_required {
            if !status.installed || !status.control_ready {
                return Err("Set up the runner service in Llama Deck before starting it. Open the app to complete setup.".into());
            }
            return linux::runner_action(state, true).await;
        }
    }
    let owner = state.clone();
    let result = tokio::task::spawn_blocking(move || owner.start_desktop_runner())
        .await
        .map_err(|error| error.to_string())?;
    if let Err(error) = crate::remote::sync(&state).await {
        state.log("error", error);
    }
    result
}

/// Stop inference and its headless owner; never leave an idle control daemon.
pub async fn stop(state: CoreState) -> Result<(), String> {
    if let Some(result) = forward::<()>(&state.data_dir, "stop_runner", serde_json::json!({})).await
    {
        result?;
        #[cfg(unix)]
        unix::wait_for_shutdown(&state.data_dir).await?;
    } else {
        #[cfg(target_os = "linux")]
        {
            let status = linux::system_status(&state.data_dir).await;
            if status.installed && status.active {
                linux::runner_action(state.clone(), false).await?;
            }
        }
    }
    let owner = state.clone();
    let result = tokio::task::spawn_blocking(move || owner.stop_runner())
        .await
        .map_err(|error| error.to_string())?;
    if let Err(error) = crate::remote::sync(&state).await {
        state.log("error", error);
    }
    result
}

/// Disk loading remains backward compatible, but a settings write must prove
/// that both peers understand fields which an older binary would silently drop.
pub(crate) fn settings_for_write(value: Value) -> Result<crate::settings::Settings, String> {
    let complete_lan_settings = value
        .get("lanAccess")
        .and_then(Value::as_object)
        .is_some_and(|lan| {
            ["enabled", "bindAddress", "port", "advertisedHost"]
                .iter()
                .all(|field| lan.contains_key(*field))
        });
    if !complete_lan_settings {
        return Err("The desktop app or background service is older than the other, or sent incomplete settings. Update and restart both from matching builds before saving settings (missing current LAN settings).".into());
    }
    serde_json::from_value(value).map_err(|error| format!("Invalid settings: {error}"))
}

/// Dispatches before any Tauri builder or GTK/WebView initialization.
pub fn run_headless(arguments: Vec<String>) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix::run_headless(arguments)
    }
    #[cfg(not(unix))]
    {
        let _ = arguments;
        Err("Headless system service mode is available on Unix platforms".into())
    }
}

pub async fn system_status(data_dir: &Path) -> SystemServiceStatus {
    #[cfg(target_os = "linux")]
    {
        linux::system_status(data_dir).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = data_dir;
        SystemServiceStatus { supported: false, setup_required: false, control_ready: true, installed: false, enabled: false, active: false, mode: "desktop".into(), reason: Some("The runner is included in this app and needs no separate service installation on this platform. Startup before login is available on Linux; app startup at login remains available here.".into()), warning: None }
    }
}

pub async fn status(state: &CoreState) -> SystemServiceStatus {
    let mut status = system_status(&state.data_dir).await;
    if state
        .gui_service_uncertain
        .load(std::sync::atomic::Ordering::Acquire)
    {
        status.control_ready = false;
        status.reason = Some("The previous service operation could not be confirmed. Wait for it to finish, then complete runner setup or retry removal.".into());
    }
    status
}

pub async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
    #[cfg(target_os = "linux")]
    {
        linux::remove(state).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        Err(RemovalError { message: "This platform uses the integrated runner and has no separate runner service to remove".into(), restore_login: true })
    }
}

/// Prepare only the operating-system integration. This never starts inference.
pub async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
    #[cfg(target_os = "linux")]
    {
        linux::prepare(state).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(system_status(&state.data_dir).await)
    }
}

pub async fn install(state: CoreState, enabled: bool) -> Result<SystemServiceStatus, String> {
    #[cfg(target_os = "linux")]
    {
        linux::install(state, enabled).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (state, enabled);
        Err("Pre-login startup is available on Linux with systemd and PolicyKit".into())
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        version: u32,
        method: String,
        params: Value,
    }
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply {
        version: u32,
        result: Option<Value>,
        error: Option<String>,
    }

    fn control_directory(data_dir: &Path) -> PathBuf {
        data_dir.join("service")
    }
    fn socket_path(data_dir: &Path) -> PathBuf {
        control_directory(data_dir).join("control.sock")
    }
    fn lock_path(data_dir: &Path) -> PathBuf {
        control_directory(data_dir).join("control.lock")
    }
    fn uid() -> u32 {
        unsafe { libc::geteuid() }
    }
    fn private_directory(directory: &Path) -> Result<(), String> {
        fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let metadata = fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
        if !metadata.is_dir() || metadata.uid() != uid() || metadata.file_type().is_symlink() {
            return Err(
                "The service control directory must be a directory owned by the current user"
                    .into(),
            );
        }
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())
    }
    fn validate_socket(data_dir: &Path) -> Result<bool, String> {
        let path = socket_path(data_dir);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(format!(
                    "Cannot inspect the headless control socket: {error}"
                ))
            }
        };
        let parent =
            fs::symlink_metadata(control_directory(data_dir)).map_err(|e| e.to_string())?;
        if !parent.is_dir()
            || parent.uid() != uid()
            || parent.mode() & 0o777 != 0o700
            || !metadata.file_type().is_socket()
            || metadata.uid() != uid()
            || metadata.mode() & 0o777 != 0o600
        {
            return Err(
                "The headless control socket must be private and owned by the current user".into(),
            );
        }
        Ok(true)
    }
    fn open_lock(data_dir: &Path, create: bool) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(lock_path(data_dir))
            .map_err(|e| e.to_string())?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.uid() != uid() || metadata.mode() & 0o777 != 0o600 {
            return Err(
                "The service control lock must be a private file owned by the current user".into(),
            );
        }
        Ok(file)
    }
    pub(super) fn daemon_available(data_dir: &Path) -> bool {
        if !matches!(validate_socket(data_dir), Ok(true)) {
            return false;
        }
        let file = match open_lock(data_dir, false) {
            Ok(file) => file,
            Err(_) => return false,
        };
        // A stale socket alone never makes the desktop adopt a nonexistent daemon.
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => {
                let _ = fs2::FileExt::unlock(&file);
                false
            }
            Err(error) => error.kind() == io::ErrorKind::WouldBlock,
        }
    }
    fn shutdown_released(data_dir: &Path) -> Result<bool, String> {
        match fs::symlink_metadata(socket_path(data_dir)) {
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        if !lock_path(data_dir).exists() {
            return Ok(true);
        }
        let file = open_lock(data_dir, false)?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => {
                fs2::FileExt::unlock(&file).map_err(|error| error.to_string())?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }
    pub(super) async fn wait_for_shutdown(data_dir: &Path) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let directory = data_dir.to_path_buf();
            if blocking(move || shutdown_released(&directory)).await? {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("The runner has not finished shutting down; its control channel or ownership lock is still active. Wait before starting it again.".into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    fn peer_uid(stream: &UnixStream) -> Result<u32, String> {
        #[cfg(target_os = "linux")]
        {
            let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
            let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let result = unsafe {
                libc::getsockopt(
                    stream.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PEERCRED,
                    (&mut credentials as *mut libc::ucred).cast(),
                    &mut length,
                )
            };
            if result != 0 {
                return Err(format!(
                    "Cannot authenticate the local service peer: {}",
                    io::Error::last_os_error()
                ));
            }
            Ok(credentials.uid)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let mut user: libc::uid_t = 0;
            let mut group: libc::gid_t = 0;
            let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) };
            if result != 0 {
                return Err(format!(
                    "Cannot authenticate the local service peer: {}",
                    io::Error::last_os_error()
                ));
            }
            Ok(user)
        }
    }
    fn authorize_peer(stream: &UnixStream) -> Result<(), String> {
        if peer_uid(stream)? != uid() {
            return Err(
                "The service control peer must use the same operating-system account".into(),
            );
        }
        Ok(())
    }
    async fn read_frame(stream: &mut UnixStream, limit: usize) -> Result<Vec<u8>, String> {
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
    async fn write_frame(
        stream: &mut UnixStream,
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
    pub(super) async fn forward<T: DeserializeOwned>(
        data_dir: &Path,
        method: &str,
        params: Value,
    ) -> Option<Result<T, String>> {
        if method == "save_settings" {
            // An old service otherwise discards fields it does not understand.
            match forward_transport::<Value>(data_dir, "get_settings", json!({})).await {
                Some(Ok(value)) => {
                    if let Err(error) = settings_for_write(value) {
                        return Some(Err(error));
                    }
                }
                Some(Err(error)) => return Some(Err(error)),
                None => return None,
            }
        }
        forward_transport(data_dir, method, params).await
    }
    async fn forward_transport<T: DeserializeOwned>(
        data_dir: &Path,
        method: &str,
        params: Value,
    ) -> Option<Result<T, String>> {
        let directory = data_dir.to_path_buf();
        match tokio::task::spawn_blocking(move || validate_socket(&directory)).await {
            Ok(Ok(false)) => return None,
            Ok(Ok(true)) => {}
            Ok(Err(error)) => return Some(Err(error)),
            Err(error) => return Some(Err(error.to_string())),
        }
        let mut stream = match tokio::time::timeout(
            Duration::from_secs(1),
            UnixStream::connect(socket_path(data_dir)),
        )
        .await
        {
            Ok(Ok(stream)) => stream,
            Ok(Err(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return None
            }
            Ok(Err(error)) => {
                return Some(Err(format!(
                    "Cannot contact the Llama Deck service: {error}"
                )))
            }
            Err(_) => {
                return Some(Err(
                    "The Llama Deck service did not accept the control connection".into(),
                ))
            }
        };
        if let Err(error) = authorize_peer(&stream) {
            return Some(Err(error));
        }
        let request = Request {
            version: IPC_VERSION,
            method: method.into(),
            params,
        };
        let result = async {
            let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
            write_frame(&mut stream, &bytes, REQUEST_LIMIT).await?;
            let bytes = read_frame(&mut stream, RESPONSE_LIMIT).await?;
            let reply: Reply = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Invalid service reply: {e}"))?;
            if reply.version != IPC_VERSION {
                return Err("The desktop and service use different control protocol versions. Restart the service after updating the app".into());
            }
            if let Some(error) = reply.error {
                return Err(error);
            }
            serde_json::from_value(reply.result.unwrap_or(Value::Null))
                .map_err(|e| format!("Invalid service result: {e}"))
        };
        Some(
            match tokio::time::timeout(REQUEST_TIMEOUT + Duration::from_secs(5), result).await {
                Ok(result) => result,
                Err(_) => Err(
                    "The Llama Deck service operation timed out; check Activity before retrying"
                        .into(),
                ),
            },
        )
    }
    fn string_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
        params
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("Missing service parameter: {key}"))
    }
    async fn blocking<T: Send + 'static>(
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|e| e.to_string())?
    }
    #[derive(Clone)]
    struct ControlState {
        core: CoreState,
        desired: Arc<AtomicBool>,
        shutting_down: Arc<AtomicBool>,
        exit_after_reply: Arc<tokio::sync::Notify>,
        runner_gate: Arc<tokio::sync::Mutex<()>>,
    }
    impl ControlState {
        fn new(core: CoreState, desired: bool) -> Self {
            Self {
                core,
                desired: Arc::new(AtomicBool::new(desired)),
                shutting_down: Arc::new(AtomicBool::new(false)),
                exit_after_reply: Arc::new(tokio::sync::Notify::new()),
                runner_gate: Arc::new(tokio::sync::Mutex::new(())),
            }
        }
        async fn runner_action(&self, requested: Option<bool>) -> Result<(), String> {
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
        async fn shutdown(&self) -> Result<(), String> {
            self.shutting_down.store(true, Ordering::Release);
            self.desired.store(false, Ordering::Release);
            let _operation = self.runner_gate.lock().await;
            let core = self.core.clone();
            blocking(move || core.stop_runner()).await
        }
    }
    async fn dispatch(control: ControlState, request: Request) -> Result<Value, String> {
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
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "get_snapshot" => {
                let mut snapshot = state.snapshot().await?;
                // An owned service remains stoppable while its engine is
                // starting or being recovered after an unexpected failure.
                snapshot["runner"]["active"] = json!(true);
                Ok(snapshot)
            }
            "get_runner_status" => {
                let mut status = state.runner_status().await;
                if status.phase == crate::tray::Phase::Stopped {
                    status.phase = crate::tray::Phase::Starting;
                }
                status.active = true;
                serde_json::to_value(status).map_err(|error| error.to_string())
            }
            "scan_models" => serde_json::to_value(blocking(move || state.scan()).await?)
                .map_err(|e| e.to_string()),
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
            "get_remote_access" => {
                serde_json::to_value(crate::remote::status(&state).await).map_err(|e| e.to_string())
            }
            "get_lan_access" => serde_json::to_value(crate::remote::lan_status(&state).await)
                .map_err(|e| e.to_string()),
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
            "reveal_remote_key" => crate::remote::reveal_key(&state).await.map(Value::String),
            "rotate_remote_key" => crate::remote::rotate_key(&state).await.map(Value::String),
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
    async fn serve_client(mut stream: UnixStream, state: ControlState) -> Result<(), String> {
        authorize_peer(&stream)?;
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
                match tokio::time::timeout(REQUEST_TIMEOUT, dispatch(state.clone(), request)).await
                {
                    Ok(result) => result,
                    Err(_) => Err(
                        "The service operation timed out; check Activity before retrying".into(),
                    ),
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
    struct SocketGuard(Option<PathBuf>);
    impl SocketGuard {
        fn remove(&mut self) {
            if let Some(path) = self.0.take() {
                let _ = fs::remove_file(path);
            }
        }
    }
    impl Drop for SocketGuard {
        fn drop(&mut self) {
            self.remove();
        }
    }
    struct Owner {
        _lock: File,
        listener: UnixListener,
        _socket: SocketGuard,
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            // Remove our socket while ownership is still exclusive. Unlocking
            // first could let a successor bind a path that our guard then deletes.
            self._socket.remove();
            // Explicit unlock also releases ownership if a fork inherited the
            // same open-file description immediately before exec.
            let _ = fs2::FileExt::unlock(&self._lock);
        }
    }
    fn bind(data_dir: &Path) -> Result<Owner, String> {
        private_directory(&control_directory(data_dir))?;
        let lock = open_lock(data_dir, true)?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .map_err(|_| "A Llama Deck headless process already owns this data directory")?;
        let path = socket_path(data_dir);
        let address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        if path.as_os_str().as_bytes().len() >= address.sun_path.len() {
            return Err("The data directory path is too long for a Unix control socket; choose a shorter --data-dir path".into());
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if !metadata.file_type().is_socket() || metadata.uid() != uid() {
                    return Err(
                        "Refusing to replace a control path that is not this user's socket".into(),
                    );
                }
                fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let listener = std::os::unix::net::UnixListener::bind(&path)
            .map_err(|e| format!("Cannot bind the private service control socket: {e}"))?;
        let socket = SocketGuard(Some(path.clone()));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let listener = UnixListener::from_std(listener).map_err(|e| e.to_string())?;
        Ok(Owner {
            _lock: lock,
            listener,
            _socket: socket,
        })
    }
    #[derive(Debug)]
    struct Arguments {
        data_dir: PathBuf,
        resources: PathBuf,
    }
    fn arguments(values: Vec<String>) -> Result<Arguments, String> {
        let mut data_dir = None;
        let mut resources = None;
        let mut args = values.into_iter();
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--headless" => {}
                "--data-dir" if data_dir.is_none() => data_dir = args.next().map(PathBuf::from),
                "--resources" if resources.is_none() => resources = args.next().map(PathBuf::from),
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
    pub(super) fn run_headless(values: Vec<String>) -> Result<(), String> {
        if uid() == 0 {
            return Err(
                "Run the headless app as your normal user; the model runner must not run as root"
                    .into(),
            );
        }
        let arguments = arguments(values)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async move {
            let state = CoreState::new(arguments.data_dir, arguments.resources)?;
            let owner = bind(&state.data_dir)?;
            println!("Llama Deck headless control ready; data directory {}", state.data_dir.display());
            let control = ControlState::new(state.clone(), true);
            let supervisor = control.clone();
            tokio::spawn(async move {
                let scan = supervisor.core.clone();
                let _ = blocking(move || scan.scan()).await;
                let mut retry = 5u64;
                loop {
                    if supervisor.shutting_down.load(Ordering::Acquire) { break; }
                    if supervisor.desired.load(Ordering::Acquire)
                        && supervisor.core.runner_transition.load(Ordering::Acquire) == 0
                        && !supervisor.core.is_runner_running() {
                        let result = supervisor.runner_action(None).await;
                        if let Err(error) = result {
                            supervisor.core.log("error", format!("Runner start failed: {error}. Automatic retry in {retry}s; Stop runner cancels retries."));
                            tokio::time::sleep(Duration::from_secs(retry)).await;
                            retry = (retry * 2).min(60);
                            continue;
                        }
                        retry = 5;
                        if let Err(error) = crate::remote::sync(&supervisor.core).await { supervisor.core.log("error", error); }
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            });
            let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
            let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| e.to_string())?;
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    _ = terminate.recv() => break,
                    _ = control.exit_after_reply.notified() => break,
                    accepted = owner.listener.accept() => {
                        let (stream, _) = accepted.map_err(|e| e.to_string())?;
                        let permit = match permits.clone().try_acquire_owned() { Ok(permit) => permit, Err(_) => continue };
                        let worker = control.clone();
                        tokio::spawn(async move { let _permit = permit; let _ = serve_client(stream, worker).await; });
                    }
                }
            }
            control.shutting_down.store(true, Ordering::Release);
            control.desired.store(false, Ordering::Release);
            if let Ok(cancellations) = state.downloads.cancellations.lock() {
                for flag in cancellations.values() { flag.store(true, std::sync::atomic::Ordering::Relaxed); }
            }
            let _operation = control.runner_gate.lock().await;
            let worker = state.clone();
            let _ = blocking(move || worker.stop_runner()).await;
            let _ = crate::remote::sync(&state).await;
            drop(owner);
            Ok(())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn directory() -> PathBuf {
            PathBuf::from("/tmp").join(format!("ld-{}", uuid::Uuid::new_v4()))
        }
        #[test]
        fn owner_cleans_socket_before_releasing_even_with_an_inherited_descriptor() {
            tauri::async_runtime::block_on(async {
                let root = directory();
                let owner = bind(&root).unwrap();
                let inherited = owner._lock.try_clone().unwrap();
                drop(owner);
                assert!(!socket_path(&root).exists());
                let successor = bind(&root).unwrap();
                drop(inherited);
                assert!(daemon_available(&root));
                assert!(socket_path(&root).exists());
                drop(successor);
                assert!(!socket_path(&root).exists());
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn shutdown_waits_for_both_the_socket_and_the_ownership_lock() {
            tauri::async_runtime::block_on(async {
                let root = directory();
                let mut owner = bind(&root).unwrap();
                assert!(!shutdown_released(&root).unwrap());
                owner._socket.remove();
                assert!(!shutdown_released(&root).unwrap());
                drop(owner);
                wait_for_shutdown(&root).await.unwrap();
                assert!(shutdown_released(&root).unwrap());
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn stop_delivers_its_reply_and_requests_whole_service_exit() {
            tauri::async_runtime::block_on(async {
                let _isolation = crate::remote::TEST_GATEWAY_LOCK.lock().await;
                let root = directory();
                let core = CoreState::new(root.clone(), root.join("runtime")).unwrap();
                let control = ControlState::new(core, true);
                let worker = control.clone();
                let owner = bind(&root).unwrap();
                let server = tokio::spawn(async move {
                    let (stream, _) = owner.listener.accept().await.unwrap();
                    serve_client(stream, worker).await.unwrap();
                    owner
                });
                forward::<()>(&root, "stop_runner", json!({}))
                    .await
                    .unwrap()
                    .unwrap();
                tokio::time::timeout(Duration::from_secs(1), control.exit_after_reply.notified())
                    .await
                    .unwrap();
                assert!(!control.desired.load(Ordering::Acquire));
                assert!(control.shutting_down.load(Ordering::Acquire));
                assert!(control
                    .runner_action(None)
                    .await
                    .unwrap_err()
                    .contains("shutting down"));
                drop(server.await.unwrap());
                wait_for_shutdown(&root).await.unwrap();
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn queued_watchdog_retry_observes_stop_and_shutdown() {
            let root = directory();
            tauri::async_runtime::block_on(async {
                let core = CoreState::new(root.clone(), root.join("runtime")).unwrap();
                let control = ControlState::new(core, true);
                let operation = control.runner_gate.lock().await;
                let worker = control.clone();
                let retry = tokio::spawn(async move { worker.runner_action(None).await });
                tokio::task::yield_now().await;
                control.desired.store(false, Ordering::Release);
                drop(operation);
                retry.await.unwrap().unwrap();
                assert!(!control.core.is_runner_running());

                let operation = control.runner_gate.lock().await;
                let worker = control.clone();
                let start = tokio::spawn(async move { worker.runner_action(Some(true)).await });
                tokio::task::yield_now().await;
                control.shutting_down.store(true, Ordering::Release);
                drop(operation);
                let error = start.await.unwrap().unwrap_err();
                assert!(error.contains("shutting down"), "{error}");
                assert!(!control.desired.load(Ordering::Acquire));
                assert!(!control.core.is_runner_running());
            });
            fs::remove_dir_all(root).unwrap();
        }
        #[test]
        fn headless_arguments_require_absolute_paths_and_reject_unknown_options() {
            let parsed = arguments(vec![
                "--headless".into(),
                "--data-dir".into(),
                "/data".into(),
                "--resources".into(),
                "/runtime".into(),
            ])
            .unwrap();
            assert_eq!(parsed.data_dir, PathBuf::from("/data"));
            assert!(arguments(vec!["--no-runner".into()]).is_err());
            assert!(arguments(vec!["--headless".into()]).is_err());
            assert!(arguments(vec![
                "--data-dir".into(),
                "relative".into(),
                "--resources".into(),
                "/runtime".into()
            ])
            .is_err());
        }
        #[test]
        fn socket_is_private_authenticated_and_has_a_single_owner() {
            tauri::async_runtime::block_on(async {
                let root = directory();
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let owner = bind(&root).unwrap();
                assert!(daemon_available(&root));
                assert_eq!(
                    fs::metadata(socket_path(&root)).unwrap().mode() & 0o777,
                    0o600
                );
                assert!(bind(&root).is_err());
                let server = tokio::spawn(async move {
                    let (stream, _) = owner.listener.accept().await.unwrap();
                    assert_eq!(peer_uid(&stream).unwrap(), uid());
                    serve_client(stream, ControlState::new(state, false))
                        .await
                        .unwrap();
                    owner
                });
                let reply: Value = forward(&root, "ping", json!({})).await.unwrap().unwrap();
                assert_eq!(reply["version"], env!("CARGO_PKG_VERSION"));
                let owner = server.await.unwrap();
                drop(owner);
                assert!(!daemon_available(&root));
                assert!(forward::<Value>(&root, "ping", json!({})).await.is_none());
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn invalid_control_paths_and_oversized_messages_are_rejected() {
            tauri::async_runtime::block_on(async {
                let root = directory();
                private_directory(&control_directory(&root)).unwrap();
                fs::write(socket_path(&root), b"not a socket").unwrap();
                assert!(bind(&root).is_err());
                assert!(forward::<Value>(&root, "ping", json!({}))
                    .await
                    .unwrap()
                    .is_err());
                fs::remove_file(socket_path(&root)).unwrap();
                let (mut sender, mut receiver) = UnixStream::pair().unwrap();
                sender.write_u32((REQUEST_LIMIT + 1) as u32).await.unwrap();
                assert!(read_frame(&mut receiver, REQUEST_LIMIT)
                    .await
                    .unwrap_err()
                    .contains("size limit"));
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn old_settings_writes_are_rejected_without_losing_enabled_lan_settings() {
            tauri::async_runtime::block_on(async {
                let _isolation = crate::remote::TEST_GATEWAY_LOCK.lock().await;
                let root = directory();
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let mut settings = state.settings_snapshot().unwrap();
                settings.lan_access.enabled = true;
                settings.lan_access.advertised_host = "192.168.1.42".into();
                let settings = state.persist_settings(settings).unwrap();
                let persisted = fs::read(root.join("settings.json")).unwrap();
                let owner = bind(&root).unwrap();
                let worker = state.clone();
                let server = tokio::spawn(async move {
                    for _ in 0..4 {
                        let (stream, _) = owner.listener.accept().await.unwrap();
                        serve_client(stream, ControlState::new(worker.clone(), false))
                            .await
                            .unwrap();
                    }
                    owner
                });
                let mut legacy = serde_json::to_value(&settings).unwrap();
                legacy.as_object_mut().unwrap().remove("lanAccess");
                legacy["contextSize"] = json!(4096);
                let mut incomplete = serde_json::to_value(&settings).unwrap();
                incomplete["lanAccess"]
                    .as_object_mut()
                    .unwrap()
                    .remove("port");
                for payload in [legacy, incomplete] {
                    // An older desktop does not have the new writer-side probe.
                    let error = forward_transport::<Value>(
                        &root,
                        "save_settings",
                        json!({"settings":payload}),
                    )
                    .await
                    .unwrap()
                    .unwrap_err();
                    assert!(error.contains("matching builds"), "{error}");
                    assert_eq!(state.settings_snapshot().unwrap(), settings);
                    assert_eq!(fs::read(root.join("settings.json")).unwrap(), persisted);
                }
                let mut current = settings.clone();
                current.context_size = 4096;
                let saved: Value = forward(&root, "save_settings", json!({"settings":current}))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(saved["contextSize"], 4096);
                assert_eq!(saved["lanAccess"]["enabled"], true);
                assert!(
                    crate::settings::load(&root.join("settings.json"))
                        .unwrap()
                        .lan_access
                        .enabled
                );
                drop(server.await.unwrap());
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn new_writer_rejects_an_old_service_before_forwarding_a_settings_write() {
            tauri::async_runtime::block_on(async {
                let root = directory();
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let settings = state.settings_snapshot().unwrap();
                let mut legacy = serde_json::to_value(&settings).unwrap();
                legacy.as_object_mut().unwrap().remove("lanAccess");
                let owner = bind(&root).unwrap();
                let server = tokio::spawn(async move {
                    let (mut stream, _) = owner.listener.accept().await.unwrap();
                    authorize_peer(&stream).unwrap();
                    let bytes = read_frame(&mut stream, REQUEST_LIMIT).await.unwrap();
                    let request: Request = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(request.method, "get_settings");
                    let reply = Reply {
                        version: IPC_VERSION,
                        result: Some(legacy),
                        error: None,
                    };
                    write_frame(
                        &mut stream,
                        &serde_json::to_vec(&reply).unwrap(),
                        RESPONSE_LIMIT,
                    )
                    .await
                    .unwrap();
                    owner
                });
                let error = forward::<Value>(&root, "save_settings", json!({"settings":settings}))
                    .await
                    .unwrap()
                    .unwrap_err();
                assert!(error.contains("matching builds"), "{error}");
                let owner = server.await.unwrap();
                assert!(
                    tokio::time::timeout(Duration::from_millis(25), owner.listener.accept())
                        .await
                        .is_err()
                );
                drop(owner);
                fs::remove_dir_all(root).unwrap();
            });
        }
        #[test]
        fn control_dispatch_uses_the_same_settings_and_never_accepts_admin_methods() {
            tauri::async_runtime::block_on(async {
                let _isolation = crate::remote::TEST_GATEWAY_LOCK.lock().await;
                let root = directory();
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let mut settings = state.settings_snapshot().unwrap();
                settings.context_size = 4096;
                let request = Request {
                    version: IPC_VERSION,
                    method: "save_settings".into(),
                    params: json!({"settings":settings}),
                };
                let saved = dispatch(ControlState::new(state.clone(), false), request)
                    .await
                    .unwrap();
                assert_eq!(saved["contextSize"], 4096);
                assert_eq!(
                    crate::settings::load(&root.join("settings.json"))
                        .unwrap()
                        .context_size,
                    4096
                );
                let request = Request {
                    version: IPC_VERSION,
                    method: "install_system_service".into(),
                    params: json!({"enabled":true}),
                };
                assert!(dispatch(ControlState::new(state, false), request)
                    .await
                    .unwrap_err()
                    .contains("Unknown"));
                fs::remove_dir_all(root).unwrap();
            });
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    const INSTALLER: &str = include_str!("../scripts/install-system-service.sh");
    fn uid() -> u32 {
        unsafe { libc::geteuid() }
    }
    fn systemctl() -> Option<PathBuf> {
        ["/usr/bin/systemctl", "/bin/systemctl"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }
    fn pkexec() -> Option<PathBuf> {
        ["/usr/bin/pkexec", "/bin/pkexec"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }
    fn pkcheck() -> Option<PathBuf> {
        ["/usr/bin/pkcheck", "/bin/pkcheck"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }
    fn unit_name() -> String {
        format!("llama-deck-{}.service", uid())
    }
    fn boot_helper() -> PathBuf {
        PathBuf::from(format!("/usr/local/libexec/llama-deck/boot-{}", uid()))
    }
    fn integration_marker() -> String {
        format!("Llama Deck service integration; UID={}; version=2", uid())
    }
    fn managed_file(path: &Path, marker: &str) -> bool {
        let Ok(metadata) = fs::symlink_metadata(path) else {
            return false;
        };
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == 0
            && metadata.mode() & 0o022 == 0
            && metadata.len() <= 128 * 1024
            && fs::read_to_string(path).is_ok_and(|text| text.contains(marker))
    }
    fn integration_ready() -> bool {
        let marker = integration_marker();
        [
            Path::new("/etc/systemd/system").join(unit_name()),
            boot_helper(),
            PathBuf::from(format!(
                "/usr/share/polkit-1/actions/io.llamadeck.service.boot-{}.policy",
                uid()
            )),
        ]
        .iter()
        .all(|path| managed_file(path, &marker))
    }
    fn authorization_command(
        binary: &Path,
        action: &str,
        verb: Option<&str>,
    ) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(binary);
        command.args([
            "--action-id",
            action,
            "--process",
            &std::process::id().to_string(),
        ]);
        if let Some(verb) = verb {
            command.args(["--detail", "unit", &unit_name(), "--detail", "verb", verb]);
        } else {
            command.args(["--detail", "program"]).arg(boot_helper());
        }
        command.kill_on_drop(true);
        command
    }
    async fn authorized(action: &str, verb: Option<&str>) -> bool {
        let Some(binary) = pkcheck() else {
            return false;
        };
        let mut command = authorization_command(&binary, action, verb);
        // No --allow-user-interaction: inspection must never display a prompt.
        tokio::time::timeout(Duration::from_secs(3), command.output())
            .await
            .is_ok_and(|result| result.is_ok_and(|output| output.status.success()))
    }
    async fn controls_authorized() -> bool {
        let boot_action = format!("io.llamadeck.service.boot-{}", uid());
        let (start, stop, boot) = tokio::join!(
            authorized("org.freedesktop.systemd1.manage-units", Some("start")),
            authorized("org.freedesktop.systemd1.manage-units", Some("stop")),
            authorized(&boot_action, None),
        );
        start && stop && boot
    }
    async fn check_unit(operation: &str) -> Option<bool> {
        let binary = systemctl()?;
        let mut command = tokio::process::Command::new(binary);
        command
            .args([operation, "--quiet", &unit_name()])
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(3), command.output())
            .await
            .ok()?
            .ok()?;
        match output.status.code()? {
            0 => Some(true),
            1 | 3 | 4 => Some(false),
            _ => None,
        }
    }
    pub(super) async fn system_status(data_dir: &Path) -> SystemServiceStatus {
        let data = data_dir.to_path_buf();
        let details = tokio::task::spawn_blocking(move || {
            let systemd = Path::new("/run/systemd/system").is_dir();
            let portable =
                std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some();
            let supported = uid() != 0
                && systemd
                && !portable
                && systemctl().is_some()
                && pkexec().is_some()
                && pkcheck().is_some();
            let installed = managed_file(
                &Path::new("/etc/systemd/system").join(unit_name()),
                &format!("# Llama Deck managed service; UID={}", uid()),
            );
            (
                supported,
                installed,
                integration_ready(),
                daemon_available(&data),
                systemd && (!portable || installed),
            )
        })
        .await
        .unwrap_or((false, false, false, false, true));
        let (supported, installed, integration_files, daemon, setup_required) = details;
        if !setup_required {
            return SystemServiceStatus {
                supported: false,
                setup_required: false,
                control_ready: true,
                installed: false,
                enabled: false,
                active: false,
                mode: "desktop".into(),
                reason: Some("The runner is included in this app and needs no separate service installation in portable mode or without systemd. Use a native package or a persistent source build on Linux with systemd for startup before login.".into()),
                warning: None,
            };
        }
        let (enabled, active) = if installed {
            tokio::join!(check_unit("is-enabled"), check_unit("is-active"))
        } else {
            (Some(false), Some(false))
        };
        let control_ready = integration_files
            && enabled.is_some()
            && active.is_some()
            && controls_authorized().await;
        SystemServiceStatus {
            supported,
            setup_required: true,
            control_ready,
            installed,
            enabled: enabled.unwrap_or(false),
            active: active.unwrap_or(false),
            mode: if daemon { "service" } else { "desktop" }.into(),
            reason: Some(if supported {
                SERVICE_WARNING.into()
            } else {
                "Runner service setup requires Linux with systemd, PolicyKit and a normal user account. Use a native installation or a persistent source build.".into()
            }),
            warning: None,
        }
    }
    fn persistent_paths(state: &CoreState) -> Result<(PathBuf, PathBuf), String> {
        if std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some() {
            return Err("Install a native package or build from a persistent source checkout before setting up the runner service; temporary AppImage mounts disappear when the app closes".into());
        }
        let executable = std::env::current_exe()
            .and_then(fs::canonicalize)
            .map_err(|e| e.to_string())?;
        let resources = fs::canonicalize(&state.resources)
            .map_err(|e| format!("Cannot resolve runtime resources: {e}"))?;
        for path in [&executable, &resources, &state.data_dir] {
            let text = path.to_string_lossy();
            if text.contains(['\n', '\r'])
                || ["/tmp/", "/var/tmp/", "/run/"]
                    .iter()
                    .any(|prefix| text.starts_with(prefix))
                || text.contains("/.mount_")
            {
                return Err("The service needs persistent executable, resource and data paths outside temporary mounts".into());
            }
        }
        crate::runner::resolve_binary(&state.settings_snapshot()?, &resources)?;
        Ok((executable, resources))
    }
    fn write_helper(state: &CoreState) -> Result<PathBuf, String> {
        let directory = state.data_dir.join("service");
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let helper = directory.join("install-system-service.sh");
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o700)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&helper)
            .map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, INSTALLER.as_bytes()).map_err(|e| e.to_string())?;
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        Ok(helper)
    }
    pub(super) async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
        let existing = system_status(&state.data_dir).await;
        if !existing.setup_required {
            return Ok(existing);
        }
        if existing.installed
            && existing.control_ready
            && !state
                .gui_service_uncertain
                .load(std::sync::atomic::Ordering::Acquire)
        {
            reconcile_boot_settings(&state, &existing).await?;
            return Ok(existing);
        }
        if !existing.supported {
            return Err(existing
                .reason
                .unwrap_or("Runner service setup is unavailable".into()));
        }
        let owner = state.clone();
        let (executable, resources, helper) = tokio::task::spawn_blocking(move || {
            let (executable, resources) = persistent_paths(&owner)?;
            let helper = write_helper(&owner)?;
            Ok::<_, String>((executable, resources, helper))
        })
        .await
        .map_err(|error| error.to_string())??;
        // Only explicit installation can change root-owned integration files.
        // No authentication path is reachable from Start, Stop or inspection.
        let mut command = tokio::process::Command::new(pkexec().ok_or("PolicyKit is unavailable")?);
        command
            .arg("/usr/bin/bash")
            .arg(helper)
            .arg("prepare")
            .arg(uid().to_string())
            .arg(executable)
            .arg(resources)
            .arg(&state.data_dir)
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(180), command.output())
            .await
            .map_err(|_| "Runner service setup or the operating-system authorization timed out. Check setup again before retrying".to_string())?
            .map_err(|error| format!("Cannot start runner service setup: {error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Runner service setup was not completed: {}",
                if detail.trim().is_empty() {
                    "operating-system authorization was cancelled or denied"
                } else {
                    detail.trim()
                }
            ));
        }
        // polkit watches its rules, which can become visible just after the
        // installer exits. Never ask for a second authorization while waiting.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let status = system_status(&state.data_dir).await;
            if status.installed && status.control_ready {
                reconcile_boot_settings(&state, &status).await?;
                state
                    .gui_service_uncertain
                    .store(false, std::sync::atomic::Ordering::Release);
                return Ok(status);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("The runner service was installed, but its controls are not available yet. Check setup again; the runner was not started.".into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    async fn reconcile_boot_settings(
        state: &CoreState,
        status: &SystemServiceStatus,
    ) -> Result<(), String> {
        let mut actual = match forward(&state.data_dir, "get_settings", json!({})).await {
            Some(result) => result?,
            None => state.settings_snapshot()?,
        };
        if actual.runner_before_login != status.enabled {
            actual.runner_before_login = status.enabled;
            persist(state, actual).await?;
        }
        Ok(())
    }
    pub(super) async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
        let previous = system_status(&state.data_dir).await;
        let visible_assets = [
            Path::new("/etc/systemd/system").join(unit_name()),
            boot_helper(),
            PathBuf::from(format!(
                "/usr/share/polkit-1/actions/io.llamadeck.service.boot-{}.policy",
                uid()
            )),
        ]
        .iter()
        .any(|path| fs::symlink_metadata(path).is_ok());
        let uncertain = state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire);
        if !previous.installed
            && !visible_assets
            && !uncertain
            && !authorized("org.freedesktop.systemd1.manage-units", Some("start")).await
        {
            return Ok(previous);
        }
        let owner = state.clone();
        let helper = tokio::task::spawn_blocking(move || write_helper(&owner))
            .await
            .map_err(|error| RemovalError {
                message: error.to_string(),
                restore_login: true,
            })?
            .map_err(|message| RemovalError {
                message,
                restore_login: true,
            })?;
        let binary = pkexec().ok_or_else(|| RemovalError {
            message: "PolicyKit is unavailable".into(),
            restore_login: true,
        })?;
        let mut command = tokio::process::Command::new(binary);
        command
            .arg("/usr/bin/bash")
            .arg(helper)
            .arg("remove")
            .arg(uid().to_string())
            .kill_on_drop(true);
        let output = match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                return Err(RemovalError {
                    message: format!("Cannot start service removal: {error}"),
                    restore_login: true,
                })
            }
            Err(_) => {
                state
                    .gui_service_uncertain
                    .store(true, std::sync::atomic::Ordering::Release);
                return Err(RemovalError { message: "Service removal timed out and its final state could not be confirmed. Login startup is temporarily disabled. Wait for the operation to finish, then retry removal or check runner setup.".into(), restore_login: false });
            }
        };
        if !output.status.success() {
            let uncertain = uncertain
                || output
                    .status
                    .code()
                    .is_none_or(|code| code == 75 || code >= 128);
            state
                .gui_service_uncertain
                .store(uncertain, std::sync::atomic::Ordering::Release);
            let detail = String::from_utf8_lossy(&output.stderr);
            let message = if detail.trim().is_empty() {
                "Operating-system approval was cancelled or denied".to_string()
            } else {
                detail.trim().to_string()
            };
            return Err(RemovalError {
                message: if uncertain {
                    format!("Service removal could not be confirmed: {message}. Login startup remains disabled. Wait before retrying removal or runner setup")
                } else {
                    format!("The runner service was not removed: {message}")
                },
                restore_login: !uncertain,
            });
        }
        state
            .gui_service_uncertain
            .store(false, std::sync::atomic::Ordering::Release);
        // The administrative transaction has committed. Remaining failures are
        // cleanup warnings, never a claim that system service removal rolled back.
        let mut result = system_status(&state.data_dir).await;
        if let Err(error) = unix::wait_for_shutdown(&state.data_dir).await {
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
            result.control_ready = false;
            result.warning = Some(format!(
                "Service removed, but its process has not finished exiting: {error}"
            ));
        }
        Ok(result)
    }
    fn runtime_command(binary: &Path, start: bool) -> tokio::process::Command {
        let action = if start { "start" } else { "stop" };
        let mut command = tokio::process::Command::new(binary);
        command
            .arg("--no-ask-password")
            .arg(action)
            .arg(unit_name())
            .kill_on_drop(true);
        command
    }
    pub(super) async fn runner_action(state: CoreState, start: bool) -> Result<(), String> {
        let action = if start { "start" } else { "stop" };
        let mut command = runtime_command(&systemctl().ok_or("systemd is unavailable")?, start);
        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .map_err(|_| format!("The runner {action} operation timed out"))?
            .map_err(|error| format!("Cannot {action} the runner's system service: {error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Could not {action} the runner's system service: {}",
                if detail.trim().is_empty() {
                    "service control is unavailable; reopen the app to repair runner setup"
                } else {
                    detail.trim()
                }
            ));
        }
        if !start {
            return unix::wait_for_shutdown(&state.data_dir).await;
        }
        // Return control before model readiness so Stop stays available while
        // the engine is loading or recovering from a startup error.
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(Ok(_)) = forward::<Value>(
                    &state.data_dir,
                    "ping",
                    json!({}),
                ).await {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
        .await
        .map_err(|_| "The runner service did not open its control channel within ten seconds. Inspect Activity for its startup error.".into())
    }
    async fn persist(
        state: &CoreState,
        configuration: crate::settings::Settings,
    ) -> Result<crate::settings::Settings, String> {
        let saved = match forward(
            &state.data_dir,
            "save_settings",
            json!({"settings":configuration}),
        )
        .await
        {
            Some(result) => result?,
            None => {
                let worker = state.clone();
                tokio::task::spawn_blocking(move || worker.persist_settings(configuration))
                    .await
                    .map_err(|e| e.to_string())??
            }
        };
        let worker = state.clone();
        let local = saved.clone();
        tokio::task::spawn_blocking(move || worker.persist_settings(local))
            .await
            .map_err(|e| e.to_string())??;
        Ok(saved)
    }
    async fn installation_failed(
        state: &CoreState,
        mut previous: crate::settings::Settings,
        uncertain: bool,
        error: String,
    ) -> String {
        // A timed-out privileged child may still finish enabling boot startup.
        if uncertain {
            previous.runner_before_login = true;
            previous.app_autostart = true;
            previous.start_minimized = true;
            previous.runner_autostart = true;
            previous.close_to_tray = true;
        }
        let restore = persist(state, previous).await.map(|_| ());
        match restore {
            Err(restore) => format!("{error}. Could not restore the startup settings: {restore}. Review Runner before login in Settings"),
            Ok(()) if uncertain => format!("{error}. Boot startup may still be enabled. Review Runner before login in Settings to reconcile its state"),
            Ok(()) => format!("{error}. The previous startup settings were restored"),
        }
    }
    pub(super) async fn install(
        state: CoreState,
        enabled: bool,
    ) -> Result<SystemServiceStatus, String> {
        let status = system_status(&state.data_dir).await;
        if !status.installed || !status.control_ready {
            return Err(
                "Complete runner service setup in the app before changing startup before login"
                    .into(),
            );
        }
        let previous: crate::settings::Settings =
            match forward(&state.data_dir, "get_settings", json!({})).await {
                Some(result) => result?,
                None => state.settings_snapshot()?,
            };
        let mut configuration = previous.clone();
        configuration.runner_before_login = enabled;
        if enabled {
            configuration.app_autostart = true;
            configuration.start_minimized = true;
            configuration.runner_autostart = true;
            configuration.close_to_tray = true;
        }
        persist(&state, configuration).await?;
        if status.enabled == enabled {
            return Ok(status);
        }
        let mut command = tokio::process::Command::new(pkexec().ok_or("PolicyKit is unavailable")?);
        command
            .arg("--disable-internal-agent")
            .arg(boot_helper())
            .arg(if enabled { "enable" } else { "disable" })
            .kill_on_drop(true);
        let output = match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
            Ok(Ok(output)) => output,
            error => {
                let (uncertain, message) = match error {
                    Ok(Err(error)) => (false, format!("Cannot change runner startup: {error}")),
                    _ => (true, "Changing runner startup timed out".into()),
                };
                return Err(installation_failed(&state, previous, uncertain, message).await);
            }
        };
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let message = format!(
                "System service configuration was not completed: {}",
                if detail.trim().is_empty() {
                    "the installed startup control is unavailable; check runner service setup"
                } else {
                    detail.trim()
                }
            );
            // The helper reserves 75 for an incomplete systemd rollback. A
            // signaled privileged process also leaves an ambiguous unit state.
            let uncertain = output
                .status
                .code()
                .is_none_or(|code| code == 75 || code >= 128);
            return Err(installation_failed(&state, previous, uncertain, message).await);
        }
        Ok(system_status(&state.data_dir).await)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ordinary_runtime_controls_cannot_install_or_prompt() {
            for (start, action) in [(true, "start"), (false, "stop")] {
                let command = runtime_command(Path::new("/usr/bin/systemctl"), start);
                let command = command.as_std();
                assert_eq!(command.get_program(), "/usr/bin/systemctl");
                let arguments: Vec<_> = command
                    .get_args()
                    .map(|arg| arg.to_str().unwrap())
                    .collect();
                assert_eq!(arguments, ["--no-ask-password", action, &unit_name()]);
            }
        }

        #[test]
        fn readiness_probes_are_noninteractive_and_match_the_installed_permissions() {
            let command = authorization_command(
                Path::new("/usr/bin/pkcheck"),
                "org.freedesktop.systemd1.manage-units",
                Some("start"),
            );
            let arguments: Vec<_> = command
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            assert_eq!(
                arguments,
                [
                    "--action-id",
                    "org.freedesktop.systemd1.manage-units",
                    "--process",
                    &std::process::id().to_string(),
                    "--detail",
                    "unit",
                    &unit_name(),
                    "--detail",
                    "verb",
                    "start"
                ]
            );
            let command = authorization_command(
                Path::new("/usr/bin/pkcheck"),
                &format!("io.llamadeck.service.boot-{}", uid()),
                None,
            );
            let arguments: Vec<_> = command
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            assert_eq!(
                &arguments[4..],
                ["--detail", "program", boot_helper().to_str().unwrap()]
            );
        }

        #[test]
        fn failed_boot_configuration_restores_the_complete_previous_settings() {
            tauri::async_runtime::block_on(async {
                let root =
                    std::env::temp_dir().join(format!("ld-restore-{}", uuid::Uuid::new_v4()));
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let mut previous = state.settings_snapshot().unwrap();
                previous.context_size = 8192;
                previous.close_to_tray = false;
                previous.lan_access.enabled = true;
                let previous = state.persist_settings(previous).unwrap();
                let mut candidate = previous.clone();
                candidate.runner_before_login = true;
                persist(&state, candidate).await.unwrap();
                let error =
                    installation_failed(&state, previous.clone(), false, "Denied".into()).await;
                assert!(
                    error.contains("previous startup settings were restored"),
                    "{error}"
                );
                assert_eq!(state.settings_snapshot().unwrap(), previous);
                assert_eq!(
                    crate::settings::load(&root.join("settings.json")).unwrap(),
                    previous
                );
                fs::remove_dir_all(root).unwrap();
            });
        }

        #[test]
        fn uncertain_boot_configuration_preserves_other_settings_and_safe_startup_flags() {
            tauri::async_runtime::block_on(async {
                let root =
                    std::env::temp_dir().join(format!("ld-uncertain-{}", uuid::Uuid::new_v4()));
                let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
                let mut previous = state.settings_snapshot().unwrap();
                previous.context_size = 8192;
                previous.lan_access.enabled = true;
                let previous = state.persist_settings(previous).unwrap();
                let error =
                    installation_failed(&state, previous.clone(), true, "Timed out".into()).await;
                assert!(
                    error.contains("Boot startup may still be enabled"),
                    "{error}"
                );
                let mut expected = previous;
                expected.runner_before_login = true;
                expected.app_autostart = true;
                expected.start_minimized = true;
                expected.runner_autostart = true;
                expected.close_to_tray = true;
                assert_eq!(state.settings_snapshot().unwrap(), expected);
                assert_eq!(
                    crate::settings::load(&root.join("settings.json")).unwrap(),
                    expected
                );
                fs::remove_dir_all(root).unwrap();
            });
        }
    }
}
