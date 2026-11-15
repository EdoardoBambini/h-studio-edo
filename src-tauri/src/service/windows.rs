//! Windows Service Control Manager integration. The runner is an actual SCM
//! bootstrap which starts the provider under the installing user account. The desktop
//! controls that service only while startup before login is enabled. Otherwise
//! inference belongs to the ordinary desktop process, without administration.
use super::control::{
    self, read_frame, write_frame, ControlState, Reply, Request, ATTACHMENT_REQUEST_LIMIT, IPC_VERSION,
    REQUEST_TIMEOUT, RESPONSE_LIMIT,
};
use super::{RemovalError, SystemServiceStatus};
use crate::CoreState;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr,
    sync::{
        atomic::Ordering,
    },
    time::Duration,
};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    System::{Pipes::*, Services::*, Threading::*},
};

const SERVICE_SCRIPT: &str = include_str!("../../scripts/manage-windows-service.ps1");
const BOOTSTRAP: &[u8] = include_bytes!(env!("HSTUDIO_WINDOWS_BOOTSTRAP_PATH"));
const CONTROL_RIGHTS: u32 =
    SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP;

fn wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}
fn os_error(context: &str) -> String {
    format!("{context}: {}", io::Error::last_os_error())
}
struct KernelHandle(HANDLE);
impl Drop for KernelHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct ServiceHandle(SC_HANDLE);
impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn sid_text(sid: PSID) -> Result<String, String> {
    let mut text = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(os_error("Cannot read the Windows account identity"));
    }
    let mut count = 0;
    unsafe {
        while *text.add(count) != 0 {
            count += 1;
        }
    }
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, count) });
    unsafe {
        LocalFree(text.cast());
    }
    Ok(value)
}
fn process_sid(process: HANDLE) -> Result<String, String> {
    let mut raw = ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 {
        return Err(os_error("Cannot authenticate the Windows process"));
    }
    let token = KernelHandle(raw);
    token_sid(token.0)
}
fn token_sid(token: HANDLE) -> Result<String, String> {
    let mut size = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size);
    }
    if size == 0 || size > 64 * 1024 {
        return Err("Invalid Windows process identity size".into());
    }
    let mut bytes = vec![0usize; (size as usize).div_ceil(mem::size_of::<usize>())];
    if unsafe { GetTokenInformation(token, TokenUser, bytes.as_mut_ptr().cast(), size, &mut size) }
        == 0
    {
        return Err(os_error("Cannot authenticate the Windows account"));
    }
    sid_text(unsafe { (*(bytes.as_ptr().cast::<TOKEN_USER>())).User.Sid })
}
pub(super) fn current_sid() -> Result<String, String> {
    process_sid(unsafe { GetCurrentProcess() })
}
fn service_name_for(owner: &str, data: &Path) -> String {
    // Account SID prevents one user's app from adopting another user's service.
    // Unicode case folding matches Windows' ordinary case-insensitive paths.
    let key = format!("{}\0{}", owner, data.to_string_lossy().to_lowercase());
    let digest = Sha256::digest(key.as_bytes());
    let suffix: String = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("HStudio-{suffix}")
}
fn identity(data: &Path) -> Result<(String, String), String> {
    let owner = current_sid()?;
    Ok((service_name_for(&owner, data), owner))
}
fn bootstrap_directory(name: &str) -> Result<PathBuf,String> {
    use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath,FOLDERID_ProgramData};
    let mut raw=ptr::null_mut();
    if unsafe{SHGetKnownFolderPath(&FOLDERID_ProgramData,0,ptr::null_mut(),&mut raw)}<0 || raw.is_null(){return Err("Cannot find Windows' protected application data directory".into());}
    let mut length=0;unsafe{while *raw.add(length)!=0{length+=1;}}
    let value=PathBuf::from(String::from_utf16_lossy(unsafe{std::slice::from_raw_parts(raw,length)}));
    unsafe{windows_sys::Win32::System::Com::CoTaskMemFree(raw.cast())};
    Ok(value.join("hStudio").join("Services").join(name))
}
fn bootstrap_command(name:&str)->Result<String,String>{Ok(format!("\"{}\" --service-name {name}",bootstrap_directory(name)?.join("h-studio-bootstrap.exe").display()))}

fn pipe_name(service: &str) -> String {
    format!(r"\\.\pipe\{service}-control-v1")
}
fn open_service(name: &str, rights: u32) -> Result<Option<ServiceHandle>, String> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(os_error("Cannot contact Windows Service Control Manager"));
    }
    let manager = ServiceHandle(manager);
    let name = wide(name);
    let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), rights) };
    if service.is_null() {
        if unsafe { GetLastError() } == ERROR_SERVICE_DOES_NOT_EXIST {
            return Ok(None);
        }
        return Err(os_error("Cannot access the hStudio provider service"));
    }
    Ok(Some(ServiceHandle(service)))
}
#[derive(Clone, Copy)]
struct NativeStatus {
    state: u32,
    pid: u32,
    enabled: bool,
    exit_code: u32,
    specific_exit_code: u32,
}
fn query(name: &str, rights: u32) -> Result<Option<NativeStatus>, String> {
    let Some(service) = open_service(name, rights)? else {
        return Ok(None);
    };
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    if unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
            mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(os_error("Cannot read the provider service status"));
    }
    unsafe {
        QueryServiceConfigW(service.0, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 64 * 1024 {
        return Err("Invalid Windows service configuration size".into());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(mem::size_of::<usize>())];
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    if unsafe { QueryServiceConfigW(service.0, config, needed, &mut needed) } == 0 {
        return Err(os_error("Cannot read the provider service configuration"));
    }
    let actual = unsafe { (*config).lpServiceStartName };
    if actual.is_null() {
        return Err("Cannot read the Windows service account".into());
    }
    let mut length = 0;
    unsafe {
        while *actual.add(length) != 0 && length < 4096 {
            length += 1;
        }
    }
    let account = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(actual, length) });
    let image=unsafe{(*config).lpBinaryPathName};let mut image_len=0;
    if image.is_null(){return Err("The Windows bootstrap has no executable".into());}
    unsafe{while *image.add(image_len)!=0 && image_len<32768{image_len+=1;}}
    let image=String::from_utf16_lossy(unsafe{std::slice::from_raw_parts(image,image_len)});
    if !account.eq_ignore_ascii_case("LocalSystem") || image!=bootstrap_command(name)? || unsafe {(*config).dwServiceType}!=SERVICE_WIN32_OWN_PROCESS {
        return Err("A different Windows service uses this installation name. Remove that installation before enabling startup in hStudio.".into());
    }
    Ok(Some(NativeStatus {
        state: status.dwCurrentState,
        pid: status.dwProcessId,
        enabled: unsafe { (*config).dwStartType } == SERVICE_AUTO_START,
        exit_code: status.dwWin32ExitCode,
        specific_exit_code: status.dwServiceSpecificExitCode,
    }))
}
fn registration_removed(data: &Path) -> bool {
    let Ok((name,_))=identity(data) else{return false;};
    matches!(query(&name,SERVICE_QUERY_CONFIG|SERVICE_QUERY_STATUS),Ok(None)) && !pipe_available(&name)
}
fn pipe_available(name:&str)->bool {
    let pipe=wide(pipe_name(name));
    unsafe{WaitNamedPipeW(pipe.as_ptr(),1)!=0 || GetLastError()==ERROR_PIPE_BUSY}
}
fn stopped_failure(native: NativeStatus, diagnostic: Option<String>) -> Option<String> {
    if native.state != SERVICE_STOPPED { return None; }
    diagnostic.filter(|message| !message.trim().is_empty()).or_else(|| {
        (native.exit_code != ERROR_SUCCESS && native.exit_code != ERROR_SERVICE_NEVER_STARTED).then(|| {
            let detail = if native.specific_exit_code == 0 {
                format!("Windows error {}", native.exit_code)
            } else {
                format!("Windows error {}, service error {}", native.exit_code, native.specific_exit_code)
            };
            format!("The Windows provider service could not start ({detail}). Try Start again, or repair startup before login in Settings.")
        })
    })
}
fn status_sync(data: &Path) -> SystemServiceStatus {
    let mut status = SystemServiceStatus {
        supported: true,
        setup_required: true,
        control_ready: false,
        installed: false,
        enabled: false,
        active: false,
        mode: "service".into(),
        reason: None,
        warning: None,
    };
    let name = match identity(data) {
        Ok((name, _)) => name,
        Err(error) => {
            status.reason = Some(error);
            return status;
        }
    };
    match query(&name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS) {
        Ok(Some(native)) => {
            status.installed = true;
            status.enabled = native.enabled;
            status.active = native.state != SERVICE_STOPPED;
            if !status.active && !pipe_available(&name) {
                status.warning = stopped_failure(native, startup_diagnostic(&name));
            }
            status.control_ready = matches!(open_service(&name, CONTROL_RIGHTS), Ok(Some(_)));
            if !status.control_ready { status.reason = Some("The provider service exists, but this Windows account cannot control it. Repair provider setup in the app to restore its scoped permissions.".into()); }
        }
        Ok(None) if bootstrap_directory(&name).is_ok_and(|path|
            path.join("h-studio-bootstrap.exe").exists() || path.join("service.config").exists()) => {
            status.installed=true;
            status.reason=Some("Windows startup registration was removed, but its protected bootstrap files remain. Retry removing startup before login; models and data are retained.".into());
        }
        Ok(None) => {
            if let Some(issue)=crate::boot_diagnostics::windows_account_startup_issue(){status.supported=false;status.reason=Some(issue.message);return status;}
            status.reason = Some("Enable startup before login to install the Windows provider service. Ordinary provider controls do not need it.".into());
        },
        Err(error) => {
            status.installed = bootstrap_directory(&name).is_ok_and(|path|
                path.join("h-studio-bootstrap.exe").exists() || path.join("service.config").exists());
            status.reason = Some(error);
        }
    }
    status
}
pub(super) async fn system_status(data: &Path) -> SystemServiceStatus {
    let data = data.to_path_buf();
    match tokio::task::spawn_blocking(move || status_sync(&data)).await {
        Ok(status) => status,
        Err(error) => SystemServiceStatus {
            supported: true,
            setup_required: true,
            control_ready: false,
            installed: false,
            enabled: false,
            active: false,
            mode: "service".into(),
            reason: Some(error.to_string()),
            warning: None,
        },
    }
}
pub(super) fn daemon_available(data: &Path) -> bool {
    identity(data)
        .ok()
        .and_then(|(name, _)| {
            query(&name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)
                .ok()
                .flatten()
        })
        .is_some_and(|status| status.state != SERVICE_STOPPED && status.pid != 0)
}
fn management_request(state: &CoreState, action: &str, enabled: bool) -> Result<Value, String> {
    let (name, owner) = identity(&state.data_dir)?;
    let executable=std::env::current_exe().map_err(|error|error.to_string())?;
    Ok(json!({"action":action,"operationId":uuid::Uuid::new_v4().to_string(),"name":name,"ownerSid":owner,"executable":executable,"dataDir":state.data_dir,"resources":state.resources,"enabled":enabled,"bootstrapBase64":base64::engine::general_purpose::STANDARD.encode(BOOTSTRAP),"bootstrapSha256":format!("{:x}",Sha256::digest(BOOTSTRAP))}))
}

fn encode_powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
fn powershell_path() -> Result<PathBuf, String> {
    let mut directory = vec![0u16; 32768];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            directory.as_mut_ptr(),
            directory.len() as u32,
        )
    } as usize;
    if length == 0 || length >= directory.len() {
        return Err(os_error("Cannot locate Windows PowerShell"));
    }
    Ok(
        PathBuf::from(String::from_utf16_lossy(&directory[..length]))
            .join("WindowsPowerShell/v1.0/powershell.exe"),
    )
}
struct ElevationError {
    message: String,
    uncertain: bool,
}
impl From<String> for ElevationError {
    fn from(message: String) -> Self {
        Self {
            message,
            uncertain: false,
        }
    }
}
fn run_elevated(powershell: PathBuf, encoded: String) -> Result<u32, ElevationError> {
    use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::SW_HIDE};
    let verb = wide("runas");
    let executable = wide(powershell);
    let parameters = wide(format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {encoded}"
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: executable.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        if unsafe { GetLastError() } == ERROR_CANCELLED {
            return Err("Windows administrator approval was cancelled"
                .to_string()
                .into());
        }
        return Err(os_error("Windows could not request administrator approval").into());
    }
    if info.hProcess.is_null() {
        return Err(ElevationError {
            message: "Windows did not return the provider setup process".into(),
            uncertain: true,
        });
    }
    let process = KernelHandle(info.hProcess);
    match unsafe { WaitForSingleObject(process.0, 180000) } {
        WAIT_OBJECT_0 => (),
        WAIT_TIMEOUT => return Err(ElevationError { message: "The Windows service operation timed out. It may still be finishing; check provider setup before retrying.".into(), uncertain: true }),
        _ => return Err(ElevationError { message: os_error("Cannot wait for Windows provider setup"), uncertain: true }),
    }
    let mut exit = 0;
    if unsafe { GetExitCodeProcess(process.0, &mut exit) } == 0 {
        return Err(ElevationError {
            message: os_error("Cannot confirm Windows provider setup"),
            uncertain: true,
        });
    }
    Ok(exit)
}
fn protect_setup_file(path:&Path)->Result<(),String>{
    let owner=current_sid()?;
    let text=wide(format!("O:{owner}D:P(A;;FA;;;{owner})(A;;FR;;;SY)(A;;FR;;;BA)"));
    let mut descriptor=ptr::null_mut();
    if unsafe{ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(),SDDL_REVISION_1,&mut descriptor,ptr::null_mut())}==0{return Err(os_error("Cannot protect provider setup request"));}
    let descriptor=SecurityDescriptor(descriptor);
    if unsafe{SetFileSecurityW(wide(path).as_ptr(),OWNER_SECURITY_INFORMATION|DACL_SECURITY_INFORMATION|PROTECTED_DACL_SECURITY_INFORMATION,descriptor.0)}==0{return Err(os_error("Cannot protect provider setup ownership"));}
    Ok(())
}
struct RequestFolder(PathBuf);
impl Drop for RequestFolder {fn drop(&mut self){let _=std::fs::remove_dir(&self.0);}}
struct RequestFile(PathBuf);
impl Drop for RequestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
async fn manage(
    state: &CoreState,
    action: &str,
    enabled: bool,
) -> Result<(), String> {
    let request=management_request(state,action,enabled)?;
    let operation_id=request["operationId"].as_str().ok_or("Missing setup operation identity")?.to_owned();
    let name=request["name"].as_str().ok_or("Missing setup identity")?.to_owned();
    let diagnostic_path=bootstrap_directory(&name)?.join(format!("setup-error-{operation_id}.txt"));
    let request=serde_json::to_vec(&request).map_err(|error|error.to_string())?;
    let directory = state.data_dir.join("service");
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| error.to_string())?;
    let _request_folder=RequestFolder(directory.clone());
    let request_path = directory.join(format!("windows-request-{}.json", uuid::Uuid::new_v4()));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&request_path)
        .await
        .map_err(|error| error.to_string())?;
    use tokio::io::AsyncWriteExt;
    file.write_all(&request)
        .await
        .map_err(|error| error.to_string())?;
    file.sync_all().await.map_err(|error| error.to_string())?;
    drop(file);
    let _request_file = RequestFile(request_path.clone());
    protect_setup_file(&request_path)?;
    // Keep the elevated command short even as the audited management script
    // grows. Read the helper once, authenticate its exact compiled-in SHA-256,
    // then execute those same bytes; a replaced temporary file cannot inject
    // privileged code between verification and invocation.
    let script_path = directory.join(format!("windows-helper-{}.ps1", uuid::Uuid::new_v4()));
    let mut script_file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script_path)
        .await
        .map_err(|error| error.to_string())?;
    let _script_file = RequestFile(script_path.clone());
    script_file
        .write_all(SERVICE_SCRIPT.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    script_file
        .sync_all()
        .await
        .map_err(|error| error.to_string())?;
    drop(script_file);
    protect_setup_file(&script_path)?;
    let encode_path = |path: &Path| {
        base64::engine::general_purpose::STANDARD.encode(path.to_string_lossy().as_bytes())
    };
    let request_digest=format!("{:x}",Sha256::digest(&request));
    let path = encode_path(&request_path);
    let script = encode_path(&script_path);
    let digest = Sha256::digest(SERVICE_SCRIPT.as_bytes());
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let body = format!("$ErrorActionPreference='Stop'; try {{ $p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{path}')); $s=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{script}')); if((Get-Item -LiteralPath $p).Length -gt 4194304 -or (Get-Item -LiteralPath $s).Length -gt 262144){{throw 'Provider setup request exceeds its size limit'}}; $b=[IO.File]::ReadAllBytes($s); $h=[Security.Cryptography.SHA256]::Create(); $d=[BitConverter]::ToString($h.ComputeHash($b)).Replace('-','').ToLowerInvariant(); if($d -ne '{digest}'){{throw 'Provider helper verification failed'}}; $q=[IO.File]::ReadAllBytes($p); $qd=[BitConverter]::ToString($h.ComputeHash($q)).Replace('-','').ToLowerInvariant(); if($qd -ne '{request_digest}'){{throw 'Provider request verification failed'}}; $r=[Convert]::ToBase64String($q); & ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString($b))) -RequestBase64 $r -RequestPath $p }} catch {{ exit 1 }}");
    let encoded = encode_powershell(&body);
    if encoded.len() > 30000 {
        return Err(
            "The Windows provider setup helper exceeds the operating system command-line limit"
                .into(),
        );
    }
    let powershell = powershell_path()?;
    let (code, details) = {
        let code =
            match tokio::task::spawn_blocking(move || run_elevated(powershell, encoded)).await {
                Ok(Ok(code)) => code,
                Ok(Err(error)) => {
                    if error.uncertain {
                        state.gui_service_uncertain.store(true, Ordering::Release);
                    }
                    return Err(error.message);
                }
                Err(error) => {
                    state.gui_service_uncertain.store(true, Ordering::Release);
                    return Err(error.to_string());
                }
            };
        let details=match tokio::fs::read(&diagnostic_path).await {Ok(bytes) if bytes.len()<=131072=>String::from_utf8_lossy(&bytes).into_owned(),_=>String::new()};
        (code, details)
    };
    if code == 75 {
        state.gui_service_uncertain.store(true, Ordering::Release);
    }
    if code != 0 {
        return Err(if details.is_empty() {
            format!("Windows could not complete the provider service {action}. Check setup and try again; models and data were retained.")
        } else {
            format!("Cannot {action} the provider service: {details}")
        });
    }
    Ok(())
}
async fn persist(
    state: &CoreState,
    configuration: crate::settings::Settings,
) -> Result<(), String> {
    let saved = match forward(
        &state.data_dir,
        "save_settings",
        json!({"settings":configuration}),
    )
    .await
    {
        Some(result) => result?,
        None => {
            let owner = state.clone();
            tokio::task::spawn_blocking(move || owner.persist_settings(configuration))
                .await
                .map_err(|error| error.to_string())??
        }
    };
    let owner = state.clone();
    tokio::task::spawn_blocking(move || owner.persist_settings(saved))
        .await
        .map_err(|error| error.to_string())??;
    Ok(())
}
async fn reconcile(state: &CoreState, enabled: bool) -> Result<(), String> {
    let mut configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
        Some(result) => result?,
        None => state.settings_snapshot()?,
    };
    if configuration.runner_before_login != enabled {
        configuration.runner_before_login = enabled;
        if enabled {
            configuration.app_autostart = true;
            configuration.start_minimized = true;
            configuration.runner_autostart = true;
            configuration.close_to_tray = true;
        }
        persist(state, configuration).await?;
    }
    Ok(())
}
async fn ensure_owner_settings(state: &CoreState) -> Result<(), String> {
    let path = state.data_dir.join("settings.json");
    if !tokio::fs::try_exists(&path)
        .await
        .map_err(|error| format!("Cannot inspect the provider configuration: {error}"))?
    {
        // Persist the installing user's actual paths before an unattended
        // owner opens the settings for the first time.
        let configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
            Some(result) => result?,
            None => state.settings_snapshot()?,
        };
        persist(state, configuration).await?;
    }
    Ok(())
}
pub(super) async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
    ensure_owner_settings(&state).await?;
    let existing = system_status(&state.data_dir).await;
    if existing.installed
        && existing.control_ready
        && existing.warning.is_none()
        && !state.gui_service_uncertain.load(Ordering::Acquire)
    {
        reconcile(&state, existing.enabled).await?;
        return Ok(existing);
    }
    if existing.active {
        return Err("Stop the provider before repairing its service installation".into());
    }
    manage(&state, "install", false).await?;
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err(status.reason.unwrap_or_else(|| "Windows installed the provider service, but this account's controls are not available. Check setup again; inference was not started.".into()));
    }
    reconcile(&state, status.enabled).await?;
    state.gui_service_uncertain.store(false, Ordering::Release);
    Ok(status)
}
/// A first before-login enable configures the protected bootstrap and automatic
/// startup in one native UAC transaction. Opening the desktop never calls it.
pub(super) async fn enable_before_login(state: CoreState) -> Result<SystemServiceStatus, String> {
    if let Some(issue)=crate::boot_diagnostics::windows_account_startup_issue(){return Err(issue.message);}
    let status = system_status(&state.data_dir).await;
    if status.installed && status.control_ready {
        return install(state, true).await;
    }
    if status.active {
        return Err("Stop the provider before enabling startup before login".into());
    }
    ensure_owner_settings(&state).await?;
    let previous = state.settings_snapshot()?;
    let mut configuration = previous.clone();
    configuration.runner_before_login = true;
    configuration.app_autostart = true;
    configuration.start_minimized = true;
    configuration.runner_autostart = true;
    configuration.close_to_tray = true;
    persist(&state, configuration).await?;
    if let Err(error) = manage(&state, "install", true).await {
        if !state.gui_service_uncertain.load(Ordering::Acquire) {
            return Err(match persist(&state, previous).await {
                Ok(()) => error,
                Err(restore) => {
                    format!("{error}. Could not restore startup preferences: {restore}")
                }
            });
        }
        return Err(error);
    }
    let actual = system_status(&state.data_dir).await;
    if !actual.installed || !actual.control_ready || !actual.enabled {
        state.gui_service_uncertain.store(true, Ordering::Release);
        return Err("Windows did not confirm before-login startup. Check its setting before starting inference; models and data were retained.".into());
    }
    state.gui_service_uncertain.store(false, Ordering::Release);
    Ok(actual)
}
pub(super) async fn install(
    state: CoreState,
    enabled: bool,
) -> Result<SystemServiceStatus, String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err("Install the provider service before changing startup before login".into());
    }
    let previous = match forward(&state.data_dir, "get_settings", json!({})).await {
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
    if status.enabled != enabled {
        if let Err(error) = manage(&state, "startup", enabled).await {
            let mut restore = previous;
            if state.gui_service_uncertain.load(Ordering::Acquire) {
                restore.runner_before_login = true;
                restore.app_autostart = true;
                restore.start_minimized = true;
                restore.runner_autostart = true;
                restore.close_to_tray = true;
            }
            return Err(match persist(&state, restore).await {
                Ok(()) => error,
                Err(restore) => {
                    format!("{error}. Could not restore startup preferences: {restore}")
                }
            });
        }
    }
    let actual = system_status(&state.data_dir).await;
    if actual.enabled != enabled {
        if actual.installed && actual.control_ready {
            reconcile(&state, actual.enabled).await?;
        } else {
            state.gui_service_uncertain.store(true, Ordering::Release);
        }
        return Err("Windows did not confirm the new provider startup setting. Check service setup before starting inference.".into());
    }
    Ok(actual)
}
pub(super) async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
    if let Err(message) = manage(&state, "remove", false).await {
        let uncertain = state.gui_service_uncertain.load(Ordering::Acquire);
        let directory = state.data_dir.clone();
        let committed = !uncertain
            && tokio::task::spawn_blocking(move || registration_removed(&directory))
                .await
                .unwrap_or(false);
        return Err(RemovalError {
            message,
            restore_login: !uncertain && !committed,
            registration_removed: committed,
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let status = system_status(&state.data_dir).await;
        if !status.installed {
            state.gui_service_uncertain.store(false, Ordering::Release);
            return Ok(status);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(RemovalError { message: "Windows is still removing the provider service. Close other Windows service management windows, then check setup again. Models and source files were retained.".into(), restore_login: false, registration_removed: false });
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}
fn startup_diagnostic(name:&str)->Option<String>{
    let path=bootstrap_directory(name).ok()?.join("last-error.txt");
    let metadata=std::fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file()||metadata.len()>131072{return None;}
    let bytes=std::fs::read(path).ok()?;let text=String::from_utf8_lossy(&bytes).trim().to_owned();(!text.is_empty()).then_some(text)
}
pub(super) async fn runner_action(state: CoreState, start: bool) -> Result<(), String> {
    let (name, _) = identity(&state.data_dir)?;
    if start {
        ensure_owner_settings(&state).await?;
        let directory = state.settings_snapshot()?.download_directory;
        if !directory.is_empty() {
            tokio::fs::create_dir_all(&directory)
                .await
                .map_err(|error| format!("Cannot prepare the download folder: {error}"))?;
        }
    }
    let service_name = name.clone();
    tokio::task::spawn_blocking(move || {
        let service = open_service(&service_name, CONTROL_RIGHTS)?
            .ok_or("Install the provider service in hStudio first")?;
        let mut status = SERVICE_STATUS::default();
        if start {
            if unsafe { StartServiceW(service.0, 0, ptr::null()) } == 0
                && unsafe { GetLastError() } != ERROR_SERVICE_ALREADY_RUNNING
            {
                return Err(startup_diagnostic(&service_name).unwrap_or_else(||os_error("Windows could not start the provider service")));
            }
        } else if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0
            && unsafe { GetLastError() } != ERROR_SERVICE_NOT_ACTIVE
        {
            return Err(os_error("Windows could not stop the provider service"));
        }
        Ok::<_, String>(())
    })
    .await
    .map_err(|error| error.to_string())??;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if start {
            if let Ok(Some(Ok(_))) = tokio::time::timeout(
                Duration::from_secs(1),
                forward::<Value>(&state.data_dir, "ping", json!({})),
            ).await {
                break;
            }
        } else if !daemon_available(&state.data_dir) {
            return Ok(());
        }
        if start && matches!(query(&name,SERVICE_QUERY_CONFIG|SERVICE_QUERY_STATUS),Ok(Some(native)) if native.state==SERVICE_STOPPED){if let Some(error)=startup_diagnostic(&name){return Err(error);}}
        if tokio::time::Instant::now() >= deadline {
            return Err(if start {
                startup_diagnostic(&name).unwrap_or_else(||"The Windows startup service did not open its control channel. Check startup setup in Settings; inference was not confirmed.".into())
            } else {
                "The Windows provider has not finished stopping. Wait before starting it again."
                    .into()
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // SCM running and an authenticated owner confirm the control channel, not
    // inference readiness. Use the ordinary RPC after that bounded startup
    // wait so device initialization can finish or report its real failure.
    forward::<()>(&state.data_dir, "start_runner", json!({}))
        .await
        .ok_or("The Windows provider control channel disappeared before inference started")?
}
pub(super) async fn wait_for_shutdown(data: &Path) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while daemon_available(data) {
        if tokio::time::Instant::now() >= deadline {
            return Err(
                "The Windows provider service is still shutting down. Wait before starting it again."
                    .into(),
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}
fn authenticate_server(pipe:&NamedPipeClient,_service:&str)->Result<(),String>{
    let mut pid=0;
    if unsafe{GetNamedPipeServerProcessId(pipe.as_raw_handle(),&mut pid)}==0{return Err(os_error("Cannot authenticate the provider owner"));}
    let process=unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid)};
    if process.is_null(){return Err(os_error("Cannot inspect the provider owner"));}
    let process=KernelHandle(process);
    if process_sid(process.0)?!=current_sid()?{return Err("The provider control owner uses a different Windows account".into());}
    Ok(())
}
fn authenticate_client(pipe: &NamedPipeServer, owner: &str) -> Result<(), String> {
    // Tokio's client requests SECURITY_IDENTIFICATION by default. Windows lets
    // us inspect that identity without SeImpersonatePrivilege or the ability to
    // act as the desktop account. Never hold this thread context across await.
    if unsafe { ImpersonateNamedPipeClient(pipe.as_raw_handle()) } == 0 {
        return Err(os_error("Cannot identify the desktop control connection"));
    }
    struct Revert;
    impl Drop for Revert {
        fn drop(&mut self) {
            if unsafe { RevertToSelf() } == 0 {
                std::process::abort();
            }
        }
    }
    let _revert = Revert;
    let mut token = ptr::null_mut();
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) } == 0 {
        return Err(os_error("Cannot read the desktop Windows identity"));
    }
    let token = KernelHandle(token);
    if token_sid(token.0)? != owner {
        return Err("The service control client must use the installing Windows account".into());
    }
    Ok(())
}
pub(super) async fn forward<T: DeserializeOwned>(
    data: &Path,
    method: &str,
    params: Value,
) -> Option<Result<T, String>> {
    if method == "save_settings" {
        match forward_transport::<Value>(data, "get_settings", json!({})).await {
            Some(Ok(settings)) => {
                if let Err(error) = super::settings_for_write(settings) {
                    return Some(Err(error));
                }
            }
            Some(Err(error)) => return Some(Err(error)),
            None => return None,
        }
    }
    forward_transport(data, method, params).await
}
async fn forward_transport<T: DeserializeOwned>(
    data: &Path,
    method: &str,
    params: Value,
) -> Option<Result<T, String>> {
    let (service, _) = match identity(data) {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    let connect_deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    let mut pipe = loop {
        match ClientOptions::new().open(pipe_name(&service)) {
            Ok(pipe) => break pipe,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                // A busy live service must not make callers fall back to a
                // detached desktop settings copy or another runner owner.
                if tokio::time::Instant::now() >= connect_deadline {
                    return Some(Err("The Windows provider control channel is busy. Wait for the current operation to finish and retry.".into()));
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => {
                return Some(Err(format!(
                    "Cannot contact the Windows provider service: {error}"
                )))
            }
        }
    };
    if let Err(error) = authenticate_server(&pipe, &service) {
        return Some(Err(error));
    }
    let request = Request {
        version: IPC_VERSION,
        method: method.into(),
        params,
    };
    let operation = async {
        let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        write_frame(&mut pipe, &bytes, request.size_limit()).await?;
        let bytes = read_frame(&mut pipe, RESPONSE_LIMIT).await?;
        let reply: Reply = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid Windows service reply: {error}"))?;
        if reply.version != IPC_VERSION {
            return Err("The desktop and Windows service use different control protocol versions. Restart the service after updating the app.".into());
        }
        if let Some(error) = reply.error {
            return Err(error);
        }
        serde_json::from_value(reply.result.unwrap_or(Value::Null))
            .map_err(|error| error.to_string())
    };
    Some(tokio::time::timeout(REQUEST_TIMEOUT + Duration::from_secs(5), operation).await.unwrap_or_else(|_| Err("The Windows provider service operation timed out; check the runtime log in Home before retrying".into())))
}
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);
impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn create_pipe(name: &str, owner: &str, first: bool) -> Result<NamedPipeServer, String> {
    // No broad Users/Everyone write permission. Only the controller and this
    // desktop account can use or create an instance; remote is rejected.
    if current_sid()?!=owner{return Err("The provider control socket must use the installing Windows account".into());}
    let sddl = wide(format!("D:P(A;;GA;;;{owner})"));
    let mut descriptor = ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(os_error("Cannot secure the Windows provider control pipe"));
    }
    let descriptor = SecurityDescriptor(descriptor);
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
            )
    }
    .map_err(|error| format!("Cannot create the private Windows provider control pipe: {error}"))
}
async fn serve_client(
    pipe: NamedPipeServer,
    control: ControlState,
    owner: String,
) -> Result<(), String> {
    // Read the request before asking Windows for its client security context.
    // ImpersonateNamedPipeClient identifies the most recently read message.
    let mut pipe = pipe;
    let bytes = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut pipe, ATTACHMENT_REQUEST_LIMIT))
        .await
        .map_err(|_| "The service request was not received in time")??;
    authenticate_client(&pipe, &owner)?;
    let mut stop = false;
    let result = match control::decode_request(&bytes) {
        Ok(request) => {
            stop = matches!(request.method.as_str(), "stop_runner" | "shutdown_owner");
            tokio::time::timeout(REQUEST_TIMEOUT, control::dispatch(control.clone(), request))
                .await
                .unwrap_or_else(|_| {
                    Err("The service operation timed out; check the runtime log in Home before retrying".into())
                })
        }
        Err(error) => Err(error),
    };
    let reply = match result {
        Ok(result) => Reply {
            version: IPC_VERSION,
            result: Some(result),
            error: None,
        },
        Err(error) => Reply {
            version: IPC_VERSION,
            result: None,
            error: Some(error),
        },
    };
    let bytes = serde_json::to_vec(&reply).map_err(|error| error.to_string())?;
    let written = tokio::time::timeout(
        Duration::from_secs(5),
        write_frame(&mut pipe, &bytes, RESPONSE_LIMIT),
    )
    .await
    .map_err(|_| "The service reply was not received in time".to_string())
    .and_then(|result| result);
    if stop && control.shutting_down.load(Ordering::Acquire) {
        control.exit_after_reply.notify_one();
    }
    written
}

#[derive(Clone)]
struct Arguments {
    name: String,
    owner: String,
    data: PathBuf,
    resources: PathBuf,
}
fn arguments(values: Vec<String>) -> Result<Arguments, String> {
    let (mut name, mut owner, mut data, mut resources) = (None, None, None, None);
    let mut values = values.into_iter();
    while let Some(value) = values.next() {
        match value.as_str() {
            "--headless" | "--windows-worker" => (),
            "--service-name" if name.is_none() => name = values.next(),
            "--owner-sid" if owner.is_none() => owner = values.next(),
            "--data-dir" if data.is_none() => data = values.next().map(PathBuf::from),
            "--resources" if resources.is_none() => resources = values.next().map(PathBuf::from),
            _ => {
                return Err(format!(
                    "Unknown or duplicate Windows service argument: {value}"
                ))
            }
        }
    }
    let arguments = Arguments {
        name: name.ok_or("Missing Windows service identity")?,
        owner: owner.ok_or("Missing Windows controller identity")?,
        data: data.ok_or("Missing service data directory")?,
        resources: resources.ok_or("Missing service runtime directory")?,
    };
    if !arguments.data.is_absolute()
        || !arguments.resources.is_absolute()
        || arguments.name != service_name_for(&arguments.owner, &arguments.data)
    {
        return Err(
            "The Windows service identity does not match its account and absolute data directory"
                .into(),
        );
    }
    Ok(arguments)
}
fn verify_worker(owner:&str)->Result<(),String>{
    if current_sid()?!=owner{return Err("The provider must use the installing Windows account".into());}
    let mut token=ptr::null_mut();
    if unsafe{OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY|TOKEN_DUPLICATE,&mut token)}==0{return Err(os_error("Cannot verify provider permissions"));}
    let token=KernelHandle(token);
    let mut admins=ptr::null_mut();
    if unsafe{ConvertStringSidToSidW(wide("S-1-5-32-544").as_ptr(),&mut admins)}==0{return Err(os_error("Cannot check administrative permissions"));}
    let mut duplicate=ptr::null_mut();
    if unsafe{DuplicateToken(token.0,SecurityIdentification,&mut duplicate)}==0{unsafe{LocalFree(admins)};return Err(os_error("Cannot check provider token"));}
    let duplicate=KernelHandle(duplicate);let mut member=0;
    let checked=unsafe{CheckTokenMembership(duplicate.0,admins,&mut member)};
    unsafe{LocalFree(admins)};
    if checked==0 || member!=0{return Err("The provider refuses to run with administrator permissions".into());}
    for name in ["SeCreateTokenPrivilege","SeTcbPrivilege","SeDebugPrivilege","SeBackupPrivilege","SeRestorePrivilege","SeTakeOwnershipPrivilege","SeAssignPrimaryTokenPrivilege","SeImpersonatePrivilege","SeLoadDriverPrivilege","SeSecurityPrivilege","SeRelabelPrivilege","SeSystemEnvironmentPrivilege","SeManageVolumePrivilege","SeTrustedCredManAccessPrivilege","SeDelegateSessionUserImpersonatePrivilege"] {
        let mut luid=LUID::default();
        if unsafe{LookupPrivilegeValueW(ptr::null(),wide(name).as_ptr(),&mut luid)}==0 {continue;}
        let mut size=0;unsafe{GetTokenInformation(token.0,TokenPrivileges,ptr::null_mut(),0,&mut size);}
        if size==0 || size>65536{return Err("Invalid provider privilege token".into());}
        let mut bytes=vec![0usize;(size as usize).div_ceil(mem::size_of::<usize>())];
        if unsafe{GetTokenInformation(token.0,TokenPrivileges,bytes.as_mut_ptr().cast(),size,&mut size)}==0{return Err(os_error("Cannot verify provider privileges"));}
        let privileges=bytes.as_ptr().cast::<TOKEN_PRIVILEGES>();let count=unsafe{(*privileges).PrivilegeCount} as usize;
        if count>2048{return Err("Invalid provider privilege count".into());}
        let entries=unsafe{std::slice::from_raw_parts((*privileges).Privileges.as_ptr(),count)};
        if entries.iter().any(|entry|entry.Luid.LowPart==luid.LowPart && entry.Luid.HighPart==luid.HighPart){return Err(format!("The provider refuses administrative privilege {name}"));}
    }
    let mut size=0;unsafe{GetTokenInformation(token.0,TokenIntegrityLevel,ptr::null_mut(),0,&mut size);}
    if size==0 || size>65536{return Err("Invalid provider integrity token".into());}
    let mut bytes=vec![0usize;(size as usize).div_ceil(mem::size_of::<usize>())];
    if unsafe{GetTokenInformation(token.0,TokenIntegrityLevel,bytes.as_mut_ptr().cast(),size,&mut size)}==0{return Err(os_error("Cannot verify provider integrity"));}
    let sid=unsafe{(*(bytes.as_ptr().cast::<TOKEN_MANDATORY_LABEL>())).Label.Sid};
    let count=unsafe{*GetSidSubAuthorityCount(sid)};if count==0{return Err("Invalid provider integrity identity".into());}
    let integrity=unsafe{*GetSidSubAuthority(sid,(count-1) as u32)};
    if integrity!=0x2000 /* SECURITY_MANDATORY_MEDIUM_RID (winnt.h) */{return Err("The provider requires normal-user integrity".into());}
    Ok(())
}
pub(super) fn run_headless(values:Vec<String>)->Result<(),String>{
    if !values.iter().any(|value|value=="--windows-worker"){return Err("Start the Windows provider from hStudio".into());}
    let arguments=arguments(values)?;verify_worker(&arguments.owner)?;
    tauri::async_runtime::block_on(run_service(arguments))
}
async fn run_service(arguments: Arguments) -> Result<(), String> {
    if !arguments.data.join("settings.json").is_file() {
        return Err("The controlling account's provider settings are missing. Open hStudio and check provider setup before starting the Windows service.".into());
    }
    let state = CoreState::new(arguments.data, arguments.resources)?;
    let control = ControlState::new(state.clone(), true);
    let name = pipe_name(&arguments.name);
    let mut listener = create_pipe(&name, &arguments.owner, true)?;
    control::start_supervisor(control.clone());
    let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
    let result = loop {
        tokio::select! {
            _ = control.exit_after_reply.notified() => break Ok(()),
            connected = listener.connect() => {
                if let Err(error) = connected { break Err(error.to_string()); }
                // Keep at least one named-pipe instance open until shutdown.
                // The initial FIRST_PIPE_INSTANCE creation rejects a squatter.
                let next = match create_pipe(&name, &arguments.owner, false) { Ok(next) => next, Err(error) => break Err(error) };
                let connected = mem::replace(&mut listener, next);
                let permit = match permits.clone().try_acquire_owned() { Ok(permit) => permit, Err(_) => continue };
                let worker = control.clone(); let owner = arguments.owner.clone();
                tokio::spawn(async move { let _permit = permit; let _ = serve_client(connected, worker, owner).await; });
            }
        }
    };
    control.shutting_down.store(true, Ordering::Release);
    control.desired.store(false, Ordering::Release);
    if let Ok(cancellations) = state.downloads.cancellations.lock() {
        for flag in cancellations.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
    control.shutdown_chat().await;
    let _gate = control.runner_gate.lock().await;
    let owner = state.clone();
    let _ = control::blocking(move || owner.stop_runner()).await;
    let _ = crate::remote::sync(&state).await;
    drop(listener);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stopped_service_warnings_distinguish_failures_from_an_idle_registration() {
        let idle = NativeStatus {state:SERVICE_STOPPED,pid:0,enabled:true,exit_code:ERROR_SUCCESS,specific_exit_code:0};
        assert!(stopped_failure(idle, None).is_none(), "A fresh registration or normal Stop is not an error");
        assert!(stopped_failure(NativeStatus {exit_code:ERROR_SERVICE_NEVER_STARTED,..idle}, None).is_none());
        assert!(stopped_failure(idle, Some("  ".into())).is_none());
        let failed = NativeStatus {exit_code:ERROR_SERVICE_SPECIFIC_ERROR,specific_exit_code:17,..idle};
        let warning = stopped_failure(failed, None).unwrap();
        assert!(warning.contains("1066") && warning.contains("17") && warning.contains("Try Start again"));
        assert_eq!(stopped_failure(failed, Some("The configured user could not sign in".into())).as_deref(), Some("The configured user could not sign in"));
        assert!(stopped_failure(NativeStatus {state:SERVICE_RUNNING,pid:100,..failed}, Some("old failure".into())).is_none(), "A live service must not show a stale startup failure");
    }
    #[test]
    fn bootstrap_command_uses_native_windows_separators() {
        let command = bootstrap_command("HStudio-000000000000000000000000").unwrap();
        assert!(!command.contains('/'), "{command}");
        assert!(command.contains(r"\hStudio\Services\"), "{command}");
    }
    #[test]
    fn identities_bind_each_user_and_data_directory(){
        let data=Path::new(r"C:\Users\example\AppData\Local\hStudio");
        let owner="S-1-5-21-1-2-3-1000";
        assert_eq!(service_name_for(owner,data),service_name_for(owner,&PathBuf::from(data.to_string_lossy().to_uppercase())));
        assert_ne!(service_name_for(owner,data),service_name_for("S-1-5-21-1-2-3-1001",data));
        assert_ne!(service_name_for(owner,data),service_name_for(owner,Path::new(r"C:\other")));
    }
    #[test]
    fn worker_arguments_reject_arbitrary_identity_and_unknown_flags(){
        let data=PathBuf::from(r"C:\Users\example\AppData\Local\hStudio");let owner="S-1-5-21-1-2-3-1000";
        let name=service_name_for(owner,&data);
        let values=vec!["--headless".into(),"--windows-worker".into(),"--service-name".into(),name,"--owner-sid".into(),owner.into(),"--data-dir".into(),data.to_string_lossy().into(),"--resources".into(),r"C:\Program Files\hStudio\resources".into()];
        assert!(arguments(values.clone()).is_ok());let mut unknown=values.clone();unknown.push("--untrusted".into());assert!(arguments(unknown).is_err());let mut wrong=values;wrong[5]="another-owner".into();assert!(arguments(wrong).is_err());
    }
}
