//! Desktop-only setup for optional OS networking components.
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos_tailscale;
use serde::Serialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub ssh_listening: bool,
    pub ssh_installed: bool,
    pub ssh_mode: String,
    pub ssh_error: Option<String>,
    pub ssh_setup_supported: bool,
    pub ssh_tailscale_allowed: Option<bool>,
    pub platform: String,
    pub tailscale_installed: bool,
    pub tailscale_before_login: Option<bool>,
    pub tailscale_state: String,
    pub tailscale_ip: Option<String>,
    pub tailscale_auth_url: Option<String>,
    pub tailscale_error: Option<String>,
}
async fn tailscale_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some(path) = macos_daemon_cli().await {
        return Some(path);
    }
    #[cfg(target_os = "windows")]
    let paths = vec![PathBuf::from(
        std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into()),
    )
    .join("Tailscale/tailscale.exe")];
    #[cfg(target_os = "macos")]
    { None }
    #[cfg(target_os = "linux")]
    let paths = vec![
        PathBuf::from("/usr/bin/tailscale"),
        PathBuf::from("/usr/local/bin/tailscale"),
    ];
    #[cfg(not(target_os = "macos"))]
    { paths.into_iter().find(|path| path.is_file()) }
}
fn tailscale_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    // The macOS app executable also provides the CLI. Explicit CLI mode keeps
    // passive status checks from launching its GUI or a system permission flow.
    command.env("TAILSCALE_BE_CLI", "1");
    #[cfg(target_os = "windows")]
    command.creation_flags(0x08000000);
    #[cfg(target_os = "macos")]
    if !macos_gui_cli(path) {
        // The open-source CLI also tries the GUI's cached local TCP endpoint
        // unless --socket is explicit. Pin daemon calls to its Unix socket.
        command.arg("--socket=/var/run/tailscaled.socket");
    }
    command
}
#[cfg(any(target_os = "macos", all(test, unix)))]
fn macos_gui_cli(path: &Path) -> bool {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if canonical.starts_with("/Applications/Tailscale.app") { return true; }
    use std::io::Read;
    let mut prefix = [0; 4096];
    let Ok(mut file) = std::fs::File::open(path) else { return false; };
    let Ok(length) = file.read(&mut prefix) else { return false; };
    prefix[..length].starts_with(b"#!") && String::from_utf8_lossy(&prefix[..length]).contains("Tailscale.app")
}
#[cfg(target_os = "linux")]
async fn desktop_account() -> Result<String, String> {
    let user = output(Command::new("/usr/bin/id").arg("-un"), 5).await?;
    if !user.status.success() {
        return Err("Could not identify the desktop account for Tailscale".into());
    }
    let user = String::from_utf8(user.stdout).map_err(|e| e.to_string())?;
    let user = user.trim();
    if user.is_empty() || user.contains(['\0', '\n', '\r']) {
        return Err("Could not identify the desktop account for Tailscale".into());
    }
    Ok(user.into())
}
async fn output(command: &mut Command, timeout: u64) -> Result<std::process::Output, String> {
    command.kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(timeout), command.output())
        .await
        .map_err(|_| "The operation timed out. Check the system dialog and try again.".to_string())?
        .map_err(|e| e.to_string())
}
pub async fn tailscale_status() -> (bool, String, Option<String>, Option<String>, Option<String>) {
    let Some(path) = tailscale_path().await else {
        return (false, "Not installed".into(), None, None, None);
    };
    match output(tailscale_command(&path).args(["status", "--json"]), 8).await {
        Ok(out) => match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(value) => {
                let (state, ip, auth) = parse_tailscale_status(&value);
                if !out.status.success() {
                    return (true, "Unavailable".into(), None, auth, Some("Tailscale did not confirm its current connection. Reconnect Tailscale and try again.".into()));
                }
                if state != "Running" {
                    return (true, state, None, auth, None);
                }
                if value["TUN"].as_bool() == Some(false) {
                    return (true, "Unavailable".into(), None, auth, Some("Tailscale is using userspace networking. Connect its system network interface to use this computer's services.".into()));
                }
                let local = tokio::task::spawn_blocking(local_tailscale_addresses).await.unwrap_or_default();
                match verified_tailscale_address(ip.as_deref(), &local) {
                    Some(ip) => (true, state, Some(ip), auth, None),
                    None => (true, "Unavailable".into(), None, auth, Some("Tailscale's current address is not active on this computer. Reconnect Tailscale; an old adapter address cannot be used.".into())),
                }
            }
            Err(_) => (
                true,
                "Unavailable".into(),
                None,
                None,
                Some(
                    String::from_utf8_lossy(&out.stderr)
                        .trim()
                        .chars()
                        .take(500)
                        .collect(),
                ),
            ),
        },
        Err(error) => (true, "Unavailable".into(), None, None, Some(error)),
    }
}
fn parse_tailscale_status(value: &Value) -> (String, Option<String>, Option<String>) {
    // Self is the daemon's current node. Never let an obsolete top-level
    // address override it after the user changes daemon or profile.
    let addresses = if value["Self"].is_object() {
        &value["Self"]["TailscaleIPs"]
    } else {
        &value["TailscaleIPs"]
    };
    let ip = (value["BackendState"] == "Running")
        .then(|| addresses.as_array())
        .flatten()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|ip| is_tail_ip(ip))
        .map(String::from);
    let auth = value["AuthURL"]
        .as_str()
        .filter(|url| url.starts_with("https://"))
        .map(String::from);
    (
        value["BackendState"]
            .as_str()
            .unwrap_or("Unavailable")
            .into(),
        ip,
        auth,
    )
}
fn local_tailscale_addresses() -> Vec<String> {
    sysinfo::Networks::new_with_refreshed_list()
        .values()
        .flat_map(|network| network.ip_networks())
        .map(|network| network.addr.to_string())
        .filter(|ip| is_tail_ip(ip))
        .collect()
}
fn verified_tailscale_address(address: Option<&str>, local: &[String]) -> Option<String> {
    address.filter(|ip| is_tail_ip(ip) && local.iter().any(|assigned| assigned == ip)).map(String::from)
}
pub(crate) fn is_tail_ip(value: &str) -> bool {
    value
        .parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
}
#[tauri::command]
pub async fn connection_setup_status(ssh_host: Option<String>, ssh_port: Option<u16>) -> Result<SetupStatus, String> {
    connection_setup_status_with_refresh(false, ssh_host.as_deref(), ssh_port.unwrap_or(22)).await
}
async fn connection_setup_status_with_refresh(
    _refresh_firewall: bool,
    ssh_host: Option<&str>,
    ssh_port: u16,
) -> Result<SetupStatus, String> {
    let (tailscale_installed, tailscale_state, tailscale_ip, tailscale_auth_url, tailscale_error) =
        tailscale_status().await;
    let ssh_error = match tailscale_ip.as_deref() {
        Some(ip) => validate_ssh_target(ssh_host, ssh_port, ip).await.err(),
        None => None,
    };
    let builtin_ssh = match tailscale_ip.as_deref() {
        Some(ip) if tailscale_state == "Running" && ssh_error.is_none() && ssh_port == 22 => tailscale_ssh_advertised(ip).await,
        _ => false,
    };
    // A pre-existing server may listen only on the tailnet address. Checking
    // loopback would miss it and offer to replace an already working setup.
    let native_ssh = match tailscale_ip.as_deref() {
        Some(ip) if tailscale_state == "Running" && ssh_error.is_none() && !builtin_ssh => ssh_banner(ip, ssh_port).await,
        _ => false,
    };
    let ssh_listening = builtin_ssh || native_ssh;
    #[cfg(target_os = "macos")]
    let ssh_setup_supported = macos_daemon_cli().await.is_some();
    #[cfg(not(target_os = "macos"))]
    let ssh_setup_supported = true;
    #[cfg(target_os = "linux")]
    let ssh_installed = std::path::Path::new("/usr/sbin/sshd").exists();
    #[cfg(target_os = "macos")]
    let ssh_installed = std::path::Path::new("/usr/sbin/sshd").exists();
    #[cfg(target_os = "windows")]
    let ssh_installed =
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32/OpenSSH/sshd.exe")
            .exists();
    #[cfg(target_os = "windows")]
    let ssh_tailscale_allowed = if ssh_port == 22 && tailscale_installed && tailscale_ip.is_some() {
        windows_ssh_tailscale_allowed(_refresh_firewall).await
    } else {
        None
    };
    #[cfg(not(target_os = "windows"))]
    let ssh_tailscale_allowed = None;
    Ok(SetupStatus {
        ssh_listening,
        ssh_installed,
        ssh_mode: if builtin_ssh { "tailscale" } else if native_ssh { "openssh" } else { "unavailable" }.into(),
        ssh_setup_supported,
        ssh_error,
        ssh_tailscale_allowed,
        platform: std::env::consts::OS.into(),
        tailscale_installed,
        tailscale_before_login: tailscale_before_login_status(false).await,
        tailscale_state,
        tailscale_ip,
        tailscale_auth_url,
        tailscale_error,
    })
}
async fn validate_ssh_target(host: Option<&str>, port: u16, active_ip: &str) -> Result<(), String> {
    if port == 0 { return Err("Enter an SSH port between 1 and 65535.".into()); }
    let host = host.map(str::trim).filter(|host| !host.is_empty()).unwrap_or(active_ip);
    if host.contains(['/', '\\', '@', ':', '\0', '\r', '\n']) || host.starts_with('-') || host.chars().any(char::is_whitespace) {
        return Err("Enter a Tailscale hostname or IPv4 address without a scheme, port or path.".into());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return if ip.to_string() == active_ip { Ok(()) } else { Err("This address does not match this computer’s active Tailscale connection. Use the detected address or its Tailscale hostname.".into()) };
    }
    let addresses = tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host((host, port)))
        .await.ok().and_then(Result::ok)
        .ok_or("The SSH hostname could not be resolved. Use this computer’s detected Tailscale address.")?;
    if addresses.into_iter().any(|address| address.ip().to_string() == active_ip) {
        Ok(())
    } else {
        Err("This hostname does not resolve to this computer’s active Tailscale connection. Use the detected address or its Tailscale hostname.".into())
    }
}
async fn ssh_banner(ip: &str, port: u16) -> bool {
    let Ok(ip) = ip.parse::<std::net::IpAddr>() else { return false; };
    if let Ok(Ok(mut stream)) = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect(std::net::SocketAddr::new(ip, port)),
    )
    .await
    {
        use tokio::io::AsyncReadExt;
        let mut banner = [0; 256];
        tokio::time::timeout(Duration::from_secs(2), stream.read(&mut banner))
            .await
            .ok()
            .and_then(Result::ok)
            .is_some_and(|n| n >= 4 && banner[..4] == *b"SSH-")
    } else {
        false
    }
}
fn advertises_tailscale_ssh(value: &Value, expected_ip: &str) -> bool {
    let (state, ip, _) = parse_tailscale_status(value);
    state == "Running" && ip.as_deref() == Some(expected_ip)
        && value["Self"]["sshHostKeys"].as_array().is_some_and(|keys| keys.iter().any(|key| {
            key.as_str().is_some_and(|key| key.starts_with("ssh-") || key.starts_with("ecdsa-"))
        }))
}
async fn tailscale_ssh_advertised(expected_ip: &str) -> bool {
    let Some(path) = tailscale_path().await else { return false; };
    let Ok(out) = output(tailscale_command(&path).args(["status", "--json"]), 8).await else { return false; };
    out.status.success() && serde_json::from_slice::<Value>(&out.stdout)
        .is_ok_and(|value| advertises_tailscale_ssh(&value, expected_ip))
}
pub async fn tailscale_setup_status() -> Result<SetupStatus, String> {
    let (tailscale_installed, tailscale_state, tailscale_ip, tailscale_auth_url, tailscale_error) =
        tailscale_status().await;
    Ok(SetupStatus {
        ssh_listening: false,
        ssh_installed: false,
        ssh_mode: "unavailable".into(),
        ssh_error: None,
        ssh_setup_supported: false,
        ssh_tailscale_allowed: None,
        platform: std::env::consts::OS.into(),
        tailscale_installed,
        tailscale_before_login: tailscale_before_login_status(false).await,
        tailscale_state,
        tailscale_ip,
        tailscale_auth_url,
        tailscale_error,
    })
}
/// A passive check never enables a service, starts a GUI, or requests elevation.
async fn tailscale_before_login_status(refresh: bool) -> Option<bool> {
    type StartupCache = tokio::sync::Mutex<Option<(std::time::Instant, Option<bool>)>>;
    static CACHE: std::sync::OnceLock<StartupCache> = std::sync::OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| tokio::sync::Mutex::new(None))
        .lock()
        .await;
    if !refresh {
        if let Some((checked, result)) = *cache {
            if checked.elapsed() < Duration::from_secs(15) {
                return result;
            }
        }
    }
    let result = tailscale_before_login_probe().await;
    *cache = Some((std::time::Instant::now(), result));
    result
}
#[cfg(any(target_os = "linux", test))]
fn persistent_unit_state(value: &str) -> Option<bool> {
    match value.trim() {
        "enabled" => Some(true),
        "disabled" | "masked" | "enabled-runtime" | "indirect" => Some(false),
        // Aliases must be resolved; static services can be socket-activated.
        _ => None,
    }
}
#[cfg(target_os = "linux")]
async fn canonical_system_unit(unit: &str) -> Option<String> {
    let out = output(
        Command::new("systemctl").args(["show", "--property=Id", "--value", unit]),
        5,
    )
    .await
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8(out.stdout).ok()?;
    let name = name.trim();
    // These are the only dependencies this module is allowed to configure.
    matches!(
        name,
        "tailscaled.service" | "ssh.service" | "sshd.service" | "ssh.socket" | "sshd.socket"
    )
    .then(|| name.to_string())
}
#[cfg(target_os = "linux")]
async fn system_unit_enabled(unit: &str) -> Option<bool> {
    let out = output(Command::new("systemctl").args(["is-enabled", unit]), 5)
        .await
        .ok()?;
    let state = String::from_utf8_lossy(&out.stdout);
    if state.trim() != "alias" {
        return persistent_unit_state(&state);
    }
    let canonical = canonical_system_unit(unit).await?;
    if canonical == unit {
        return None;
    }
    let out = output(
        Command::new("systemctl").args(["is-enabled", &canonical]),
        5,
    )
    .await
    .ok()?;
    persistent_unit_state(&String::from_utf8_lossy(&out.stdout))
}
#[cfg(target_os = "linux")]
async fn system_unit_active(unit: &str) -> bool {
    output(Command::new("systemctl").args(["is-active", unit]), 5)
        .await.ok().is_some_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "active")
}
#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn prepare_existing_native_ssh(remote_enabled: bool, ssh_mode: &str, service_active: bool) -> bool {
    remote_enabled && ssh_mode != "tailscale" && service_active
}
#[cfg(target_os = "linux")]
async fn tailscale_before_login_probe() -> Option<bool> {
    tailscale_path().await?;
    system_unit_enabled("tailscaled.service").await
}
#[cfg(any(target_os = "macos", test))]
const MACOS_TAILSCALE_DAEMONS: [&str; 2] = ["com.tailscale.tailscaled", "homebrew.mxcl.tailscale"];
#[cfg(any(target_os = "macos", test))]
fn macos_daemon_plist(label: &str) -> Option<PathBuf> {
    MACOS_TAILSCALE_DAEMONS
        .contains(&label)
        .then(|| PathBuf::from("/Library/LaunchDaemons").join(format!("{label}.plist")))
}
#[cfg(target_os = "macos")]
async fn macos_daemon_cli() -> Option<PathBuf> {
    if let Some(path) = macos_tailscale::managed_cli().await { return Some(path); }
    let mut registered = false;
    for label in MACOS_TAILSCALE_DAEMONS {
        if !macos_daemon_plist(label).is_some_and(|path| path.is_file()) {
            continue;
        }
        let target = format!("system/{label}");
        if output(Command::new("/bin/launchctl").args(["print", &target]), 5)
            .await
            .ok()
            .is_some_and(|out| out.status.success())
        {
            registered = true;
            break;
        }
    }
    if !registered && !macos_tailscale::daemon_socket_exists() {
        return None;
    }
    let mut candidates = vec![
        PathBuf::from("/usr/local/bin/tailscale"),
        PathBuf::from("/opt/homebrew/bin/tailscale"),
        PathBuf::from("/opt/homebrew/opt/tailscale/bin/tailscale"),
        PathBuf::from("/usr/local/opt/tailscale/bin/tailscale"),
    ];
    // A custom daemon may have no CLI on PATH. Our bundled open-source CLI
    // can read its standard socket without installing another daemon.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(directory) = exe.parent() {
            candidates.push(directory.join("../Resources/tailscale/tailscale"));
            candidates.push(directory.join("tailscale/tailscale"));
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/tailscale/tailscale"));
    candidates.into_iter()
    .find(|path| path.is_file() && !macos_gui_cli(path))
}
#[cfg(target_os = "macos")]
async fn tailscale_before_login_probe() -> Option<bool> {
    tailscale_path().await?;
    if macos_tailscale::managed_cli().await.is_some() {
        return Some(true);
    }
    for label in MACOS_TAILSCALE_DAEMONS {
        if macos_daemon_plist(label).is_some_and(|path| path.is_file())
            && output(Command::new("/bin/launchctl").args(["print", &format!("system/{label}")]), 5).await.ok().is_some_and(|out| out.status.success()) {
            return Some(true);
        }
    }
    Some(false)
}
#[cfg(any(target_os = "windows", test))]
fn unattended_preference(value: &Value) -> Option<bool> {
    value
        .get("unattended")
        .and_then(Value::as_bool)
        .or_else(|| value.get("ForceDaemon").and_then(Value::as_bool))
}
#[cfg(target_os = "windows")]
async fn windows_unattended(path: &Path) -> Option<bool> {
    let out = output(
        tailscale_command(path).args(["get", "--json", "unattended"]),
        8,
    )
    .await
    .ok()?;
    if out.status.success() {
        return serde_json::from_slice::<Value>(&out.stdout)
            .ok()
            .as_ref()
            .and_then(unattended_preference);
    }
    let out = output(tailscale_command(path).args(["debug", "prefs"]), 8)
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value = serde_json::from_slice::<Value>(&out.stdout).ok()?;
    // ForceDaemon is omitted when false by older versions' prefs JSON.
    unattended_preference(&value).or_else(|| {
        value
            .get("WantRunning")
            .and_then(Value::as_bool)
            .map(|_| false)
    })
}
#[cfg(target_os = "windows")]
async fn windows_service_automatic(name: &str) -> Option<bool> {
    if !matches!(name, "Tailscale" | "sshd") {
        return None;
    }
    let script = format!("$ErrorActionPreference='Stop';$service=Get-CimInstance Win32_Service -Filter \"Name='{name}'\";if(!$service){{'null'}}else{{($service.StartMode -eq 'Auto') | ConvertTo-Json -Compress}}");
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    command.creation_flags(0x08000000);
    let out = output(&mut command, 8).await.ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice::<Option<bool>>(&out.stdout)
        .ok()
        .flatten()
}
#[cfg(target_os = "windows")]
async fn windows_ssh_service_running() -> bool {
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $service=Get-Service -Name sshd -ErrorAction SilentlyContinue; [bool]($service -and $service.Status -eq 'Running') | ConvertTo-Json -Compress"]);
    command.creation_flags(0x08000000);
    output(&mut command, 8).await.ok().is_some_and(|out| out.status.success() && serde_json::from_slice::<bool>(&out.stdout).unwrap_or(false))
}
#[cfg(target_os = "windows")]
async fn tailscale_before_login_probe() -> Option<bool> {
    let path = tailscale_path().await?;
    Some(windows_unattended(&path).await? && windows_service_automatic("Tailscale").await?)
}

/// Explicit before-login setup only. May install the bundled macOS system
/// component and request sign-in; ordinary startup must never call this path.
pub(crate) async fn prepare_before_login_network(
    _settings: &crate::settings::Settings,
    _resources: &Path,
) -> Result<(), String> {
    let status = connection_setup_status(None, None).await?;
    let configured_tailscale = (_settings.ssh_access.enabled || _settings.remote_chat.enabled)
        && status.tailscale_installed && status.tailscale_ip.is_some();
    #[cfg(target_os = "macos")]
    if configured_tailscale
        && tailscale_before_login_status(true).await != Some(true)
    {
        let result = macos_tailscale::ensure(_resources).await?;
        if !result.connected || result.address.is_none() {
            return Err("Tailscale did not confirm a connected system service".into());
        }
        let _ = tailscale_before_login_status(true).await;
        // GUI and daemon profiles are distinct. Stored browser registrations
        // remain intact; the setup confirmation explains the possible address change.
        if result.address_changed {
            eprintln!("Tailscale system setup changed the address from {:?} to {:?}", result.previous_address, result.address);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let mut units = Vec::new();
        if configured_tailscale && system_unit_enabled("tailscaled.service").await != Some(true) {
            units.push("tailscaled.service".to_string());
        }
        if _settings.ssh_access.enabled && status.ssh_mode != "tailscale" && status.ssh_installed {
            let socket_startup = system_unit_enabled("ssh.socket").await == Some(true)
                || system_unit_enabled("sshd.socket").await == Some(true);
            if !socket_startup {
                // Service/socket activity also recognizes an existing custom
                // SSH port. Never enable an inactive unrelated SSH daemon just
                // because the executable is installed on this computer.
                for unit in ["ssh.socket", "sshd.socket", "ssh.service", "sshd.service"] {
                    if prepare_existing_native_ssh(_settings.ssh_access.enabled, &status.ssh_mode, system_unit_active(unit).await) {
                        if system_unit_enabled(unit).await == Some(false) {
                            if let Some(canonical) = canonical_system_unit(unit).await { units.push(canonical); }
                        }
                        break;
                    }
                }
            }
        }
        if !units.is_empty() {
            elevate(&format!(
                "set -eu; systemctl enable --now {}",
                units.join(" ")
            ))
            .await?;
        }
        if configured_tailscale && tailscale_before_login_status(true).await != Some(true) {
            return Err("Tailscale is not configured to start before login. Enable its system service before enabling Provider before login.".into());
        }
    }
    #[cfg(target_os = "windows")]
    {
        let mut service_names = Vec::new();
        if configured_tailscale {
            let path = tailscale_path()
                .await
                .ok_or("Tailscale is no longer installed")?;
            if windows_unattended(&path).await != Some(true) {
                // Keep this change in the selected desktop-owned profile. An
                // elevated process under a different administrator account must
                // never silently choose that administrator's Tailscale profile.
                let out = output(
                    tailscale_command(&path).args(["set", "--unattended=true"]),
                    15,
                )
                .await?;
                if !out.status.success() {
                    return Err("Tailscale could not enable Run unattended for this account. Enable it in Tailscale → Preferences → Run unattended, then enable Provider before login again.".into());
                }
            }
            if windows_service_automatic("Tailscale").await != Some(true) {
                service_names.push("Tailscale");
            }
        }
        if status.ssh_installed
            && prepare_existing_native_ssh(_settings.ssh_access.enabled, &status.ssh_mode, windows_ssh_service_running().await)
            && windows_service_automatic("sshd").await != Some(true)
        {
            service_names.push("sshd");
        }
        if !service_names.is_empty() {
            let script = service_names.iter().map(|name| format!("Set-Service -Name '{name}' -StartupType Automatic;Start-Service -Name '{name}';")).collect::<String>();
            elevate(&format!("$ErrorActionPreference='Stop';{script}")).await?;
        }
        if configured_tailscale && tailscale_before_login_status(true).await != Some(true) {
            return Err("Tailscale did not confirm unattended startup. Check its Run unattended setting before enabling Provider before login.".into());
        }
    }
    Ok(())
}
/// Only explicit setup may install, start or authorize the system daemon.
/// Opening a page and polling status never enter this path.
pub async fn setup_tailscale(resources: &Path) -> Result<SetupStatus, String> {
    static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SETUP.lock().await;
    #[cfg(target_os = "macos")]
    {
        if macos_daemon_cli().await.is_none() || macos_tailscale::managed_cli().await.is_some() {
            let result = macos_tailscale::ensure(resources).await?;
            if !result.connected { return Err("Tailscale sign-in did not finish".into()); }
            let _ = tailscale_before_login_status(true).await;
            return tailscale_setup_status().await;
        }
    }
    let _ = resources;
    if tailscale_path().await.is_none() {
        install_tailscale().await?;
    }
    #[cfg(target_os = "linux")]
    prepare_linux_tailscale().await?;
    #[cfg(target_os = "windows")]
    if windows_service_automatic("Tailscale").await != Some(true) || !windows_tailscale_service_running().await {
        elevate("$ErrorActionPreference='Stop'; Set-Service -Name Tailscale -StartupType Automatic; Start-Service -Name Tailscale").await?;
    }
    #[cfg(target_os = "windows")]
    set_windows_unattended().await?;
    let status = tailscale_setup_status().await?;
    if status.tailscale_state != "Running" || status.tailscale_ip.is_none() {
        tailscale_connect().await?;
        wait_for_tailscale_login().await?;
    }
    #[cfg(target_os = "windows")]
    ensure_windows_unattended().await?;
    let _ = tailscale_before_login_status(true).await;
    tailscale_setup_status().await
}
async fn wait_for_tailscale_login() -> Result<SetupStatus, String> {
    let until = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        let status = tailscale_setup_status().await?;
        if status.tailscale_state == "Running" && status.tailscale_ip.is_some() { return Ok(status); }
        if tokio::time::Instant::now() >= until { return Err("Tailscale sign-in did not finish. Try connecting again.".into()); }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
async fn elevate(script: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let out = output(
        Command::new("/usr/bin/pkexec").args(["/bin/sh", "-c", script]),
        600,
    )
    .await?;
    #[cfg(target_os = "macos")]
    let out = {
        let escaped = script.replace('\\', "\\\\").replace('"', "\\\"");
        output(
            Command::new("/usr/bin/osascript").args([
                "-e",
                &format!("do shell script \"{escaped}\" with administrator privileges"),
            ]),
            600,
        )
        .await?
    };
    #[cfg(target_os = "windows")]
    let out = {
        use base64::Engine;
        let bytes = script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        let outer=format!("$p=Start-Process powershell.exe -Verb RunAs -Wait -PassThru -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{encoded}';exit $p.ExitCode");
        output(
            Command::new("powershell.exe").args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &outer,
            ]),
            600,
        )
        .await?
    };
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "System setup did not complete. {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
#[tauri::command]
pub async fn enable_ssh_server(ssh_host: Option<String>, ssh_port: Option<u16>) -> Result<SetupStatus, String> {
    let port = ssh_port.unwrap_or(22);
    let status = connection_setup_status(ssh_host.clone(), Some(port)).await?;
    if status.tailscale_state != "Running" || status.tailscale_ip.is_none() {
        return Err("Connect this computer to Tailscale before setting up SSH.".into());
    }
    if let Some(error) = &status.ssh_error { return Err(error.clone()); }
    // Preserve existing authentication; built-in Tailscale SSH takes over
    // tailnet port 22, so an existing usable server must not be replaced.
    if status.ssh_listening && status.ssh_tailscale_allowed != Some(false) {
        return Ok(status);
    }
    if port != 22 {
        return Err(format!("No SSH server was detected on port {port}. Check the existing server’s configuration, or use port 22 for Tailscale SSH setup."));
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        if !status.ssh_setup_supported {
            return Err("Set up the Tailscale system connection before enabling Tailscale SSH.".into());
        }
        let path = tailscale_path().await.ok_or("Tailscale is no longer installed")?;
        let out = output(tailscale_command(&path).args(["set", "--ssh=true"]), 15).await?;
        if !out.status.success() {
            let error = String::from_utf8_lossy(&out.stderr);
            if !error.to_lowercase().contains("access denied") && !error.to_lowercase().contains("permission denied") {
                return Err(format!("Tailscale SSH could not be enabled. {}", error.trim()));
            }
            let trusted_path = administrative_cli_path(&path)?;
            let path = trusted_path.to_str().ok_or("Invalid Tailscale command path")?;
            let quoted = format!("'{}'", path.replace('\'', "'\\''"));
            let socket = if cfg!(target_os = "macos") { " --socket=/var/run/tailscaled.socket" } else { "" };
            elevate(&format!("{quoted}{socket} set --ssh=true")).await?;
        }
    }
    #[cfg(target_os = "windows")]
    elevate(&windows_enable_ssh_script()).await?;
    connection_setup_status_with_refresh(true, ssh_host.as_deref(), port).await
}
#[cfg(unix)]
fn administrative_cli_path(path: &Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let canonical = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    for ancestor in canonical.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor).map_err(|error| error.to_string())?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 || metadata.file_type().is_symlink() {
            return Err("The Tailscale command and its installation folders must be administrator-owned before it can be run with administrator permission.".into());
        }
    }
    Ok(canonical)
}
// Both scripts use the actual Tailscale tunnel adapters, not a network
// profile: Windows may classify the tailnet interface as Public.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_TAILSCALE_ADAPTERS: &str = r#"
$tailAliases = @(Get-NetAdapter -IncludeHidden -ErrorAction Stop |
    Where-Object { $_.InterfaceDescription -match '^Tailscale(?:\b|$)' } |
    Select-Object -ExpandProperty Name -Unique)
"#;
#[cfg(any(target_os = "windows", test))]
fn windows_enable_ssh_script() -> String {
    // A fresh OS install creates its own broad firewall rule. Remove it only
    // when this operation created it; preserve existing user SSH configuration.
    format!(r#"$ErrorActionPreference='Stop'
{WINDOWS_TAILSCALE_ADAPTERS}
if($tailAliases.Count -eq 0) {{ throw 'Connect Tailscale before enabling SSH.' }}
$existingDefaultRule = Get-NetFirewallRule -Name OpenSSH-Server-In-TCP -ErrorAction SilentlyContinue
$freshInstall = !(Get-Service sshd -ErrorAction SilentlyContinue)
if($freshInstall) {{
    try {{ Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null }}
    finally {{ if(!$existingDefaultRule) {{ Get-NetFirewallRule -Name OpenSSH-Server-In-TCP -ErrorAction SilentlyContinue | Remove-NetFirewallRule }} }}
}}
Get-NetFirewallRule -Name HStudio-SSH-Tailscale -ErrorAction SilentlyContinue | Remove-NetFirewallRule
New-NetFirewallRule -Name HStudio-SSH-Tailscale -DisplayName 'hStudio SSH (Tailscale)' -Direction Inbound -Protocol TCP -LocalPort 22 -RemoteAddress '100.64.0.0/10' -InterfaceAlias $tailAliases -Action Allow -Profile Any | Out-Null
Set-Service sshd -StartupType Automatic
Start-Service sshd
"#)
}
#[cfg(any(target_os = "windows", test))]
fn windows_ssh_tailscale_probe_script() -> String {
    format!(
        r#"$ErrorActionPreference='Stop'
{WINDOWS_TAILSCALE_ADAPTERS}
if($tailAliases.Count -eq 0) {{ 'null'; exit 0 }}
$rule = Get-NetFirewallRule -PolicyStore ActiveStore -Name HStudio-SSH-Tailscale -ErrorAction SilentlyContinue
if(!$rule) {{ 'null'; exit 0 }}
$allowed = $false
if($rule -and @($rule).Count -eq 1 -and $rule.Enabled -eq 'True' -and $rule.Direction -eq 'Inbound' -and $rule.Action -eq 'Allow' -and $rule.Profile -eq 'Any') {{
    $port = $rule | Get-NetFirewallPortFilter
    $address = $rule | Get-NetFirewallAddressFilter
    $interface = $rule | Get-NetFirewallInterfaceFilter
    $aliases = @($interface.InterfaceAlias)
    $ranges = @($address.RemoteAddress)
    $tailRange = @('100.64.0.0/10','100.64.0.0/255.192.0.0','100.64.0.0-100.127.255.255')
    $allowed = ($port.Protocol -eq 'TCP' -or $port.Protocol -eq '6') -and @($port.LocalPort).Count -eq 1 -and $port.LocalPort -eq '22' -and $ranges.Count -eq 1 -and $tailRange -contains $ranges[0] -and $aliases.Count -eq $tailAliases.Count -and @($aliases | Where-Object {{ $tailAliases -notcontains $_ }}).Count -eq 0
}}
$allowed | ConvertTo-Json -Compress
"#
    )
}
#[cfg(target_os = "windows")]
async fn windows_ssh_tailscale_allowed(refresh: bool) -> Option<bool> {
    type FirewallCache = tokio::sync::Mutex<Option<(std::time::Instant, Option<bool>)>>;
    static CACHE: std::sync::OnceLock<FirewallCache> = std::sync::OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| tokio::sync::Mutex::new(None))
        .lock()
        .await;
    if !refresh {
        if let Some((checked, allowed)) = *cache {
            if checked.elapsed() < Duration::from_secs(15) {
                return allowed;
            }
        }
    }
    let mut command = Command::new("powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &windows_ssh_tailscale_probe_script(),
    ]);
    command.creation_flags(0x08000000); // No console window for passive checks.
    let allowed = match output(&mut command, 12).await {
        Ok(out) if out.status.success() => serde_json::from_slice::<Option<bool>>(&out.stdout)
            .ok()
            .flatten(),
        _ => None,
    };
    *cache = Some((std::time::Instant::now(), allowed));
    allowed
}
async fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new("/usr/bin/open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    let out = output(&mut command, 15).await?;
    if out.status.success() {
        Ok(())
    } else {
        Err("Could not open the browser".into())
    }
}
async fn install_tailscale() -> Result<SetupStatus, String> {
    #[cfg(target_os = "linux")]
    {
        // Fixed repository endpoints; apt verifies packages using the vendor key.
        // No downloaded script is executed with elevated privileges.
        // Authorize the desktop account during this same elevation. Otherwise
        // the first `up` would require a second pkexec dialog after installation.
        let user = desktop_account().await?;
        let script = linux_tailscale_install_script(&user)?;
        elevate(&script).await?;
    }
    #[cfg(target_os = "windows")]
    install_windows_tailscale().await?;
    #[cfg(target_os = "macos")]
    { Err("The bundled Tailscale system setup must be used on macOS.".into()) }
    #[cfg(not(target_os = "macos"))]
    tailscale_setup_status().await
}
#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux_tailscale_install_script(operator: &str) -> Result<String, String> {
    if operator.is_empty() || operator.contains(['\0', '\n', '\r']) {
        return Err("Could not identify the desktop account for Tailscale".into());
    }
    let script = r#"set -eu
. /etc/os-release
case "$ID" in
ubuntu|debian)
 case "${VERSION_CODENAME:-}" in ''|*[!a-z0-9]*) echo 'Unsupported distribution version' >&2; exit 1;; esac
 if ! command -v curl >/dev/null; then apt-get update; DEBIAN_FRONTEND=noninteractive apt-get install -y curl ca-certificates; fi
 temp=$(mktemp -d); trap 'rm -rf "$temp"' EXIT
 curl --proto '=https' --tlsv1.2 -fsSL "https://pkgs.tailscale.com/stable/$ID/$VERSION_CODENAME.noarmor.gpg" -o "$temp/key.gpg"
 install -m 644 "$temp/key.gpg" /usr/share/keyrings/h-studio-tailscale.gpg
 printf 'deb [signed-by=/usr/share/keyrings/h-studio-tailscale.gpg] https://pkgs.tailscale.com/stable/%s %s main\n' "$ID" "$VERSION_CODENAME" > /etc/apt/sources.list.d/h-studio-tailscale.list
 apt-get update -o Dir::Etc::sourcelist=sources.list.d/h-studio-tailscale.list -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0
 DEBIAN_FRONTEND=noninteractive apt-get install -y tailscale
 ;;
fedora) command -v curl >/dev/null || dnf install -y curl ca-certificates; curl --proto '=https' --tlsv1.2 -fsSL https://pkgs.tailscale.com/stable/fedora/tailscale.repo -o /etc/yum.repos.d/tailscale.repo; dnf install -y tailscale ;;
arch) pacman -S --needed --noconfirm tailscale ;;
*) echo 'Use the official Tailscale installer for this Linux distribution.' >&2; exit 1;;
esac
systemctl enable --now tailscaled
"#;
    // Tailscale's operator role permits this account to log in and reconnect
    // without granting the app root privileges or adding a sudo/polkit rule.
    Ok(format!(
        "{script}tailscale set --operator='{}'\n",
        operator.replace('\'', "'\\''")
    ))
}
#[cfg(target_os = "linux")]
async fn prepare_linux_tailscale() -> Result<(), String> {
    let cli = tailscale_path().await.ok_or("The Tailscale system command is missing")?;
    let user = desktop_account().await?;
    let operator = output(tailscale_command(&cli).args(["debug", "prefs"]), 8).await.ok()
        .filter(|value| value.status.success())
        .and_then(|value| serde_json::from_slice::<Value>(&value.stdout).ok())
        .and_then(|value| value["OperatorUser"].as_str().map(str::to_owned));
    let uid = unsafe { libc::geteuid() }.to_string();
    let is_operator = operator.as_deref().is_some_and(|operator| operator == user || operator == uid);
    if operator.as_deref().is_some_and(|operator| !operator.is_empty()) && !is_operator {
        return Err(format!("This Tailscale daemon is managed by {operator}. Complete its setup from that account."));
    }
    if system_unit_enabled("tailscaled.service").await == Some(true)
        && system_unit_active("tailscaled.service").await
        && is_operator {
        return Ok(());
    }
    let trusted = administrative_cli_path(&cli)?;
    let quoted = format!("'{}'", trusted.to_str().ok_or("Invalid Tailscale command path")?.replace('\'', "'\\''"));
    let user = user.replace('\'', "'\\''");
    // Service startup and operator authorization share one explicit elevation.
    elevate(&format!("set -eu; systemctl enable --now tailscaled.service; {quoted} set --operator='{user}'")).await
}
#[cfg(any(target_os = "windows", test))]
fn windows_tailscale_installer_name(value: &str) -> bool {
    value.starts_with("tailscale-setup-") && value.ends_with(".msi")
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
}
#[cfg(any(target_os = "windows", test))]
fn windows_tailscale_install_script(name: &str, transaction: &str) -> Result<String, String> {
    if !windows_tailscale_installer_name(name) || transaction.len() != 32
        || !transaction.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid Tailscale installer request".into());
    }
    Ok(format!(r#"$ErrorActionPreference='Stop'
$root=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'hStudio-Tailscale-setup-{transaction}'
if(Test-Path -LiteralPath $root) {{ throw 'The Tailscale setup directory already exists.' }}
New-Item -ItemType Directory -Path $root -ErrorAction Stop | Out-Null
try {{
    $acl=New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true,$false)
    foreach($sid in @('S-1-5-18','S-1-5-32-544')) {{
        $identity=New-Object System.Security.Principal.SecurityIdentifier($sid)
        $rule=New-Object System.Security.AccessControl.FileSystemAccessRule($identity,'FullControl','ContainerInherit,ObjectInherit','None','Allow')
        $acl.AddAccessRule($rule)
    }}
    Set-Acl -LiteralPath $root -AclObject $acl
    if((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint) {{ throw 'Invalid Tailscale setup directory.' }}
    $msi=Join-Path $root '{name}'
    Invoke-WebRequest -UseBasicParsing -Uri 'https://pkgs.tailscale.com/stable/{name}' -OutFile $msi
    if((Get-Item -LiteralPath $msi).Length -gt 134217728) {{ throw 'The Tailscale installer exceeds its size limit.' }}
    $signature=Get-AuthenticodeSignature -LiteralPath $msi
    if($signature.Status -ne 'Valid' -or !$signature.SignerCertificate -or $signature.SignerCertificate.Subject -notmatch '(?:^|,\s*)O=Tailscale Inc\.?(?:,|$)') {{ throw 'The official Tailscale installer signature is invalid.' }}
    $process=Start-Process -FilePath "$env:WINDIR\System32\msiexec.exe" -ArgumentList @('/i',('"'+$msi+'"'),'/qn','/norestart','TS_NOLAUNCH=1','TS_UNATTENDEDMODE=always') -Wait -PassThru
    if($process.ExitCode -notin @(0,3010)) {{ throw "The Tailscale installer failed (exit $($process.ExitCode))." }}
    Set-Service -Name Tailscale -StartupType Automatic
    Start-Service -Name Tailscale
}} finally {{ Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }}
"#))
}
#[cfg(target_os = "windows")]
async fn install_windows_tailscale() -> Result<(), String> {
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "amd64", "aarch64" => "arm64", "x86" => "x86",
        _ => return Err("Tailscale does not provide an installer for this Windows architecture.".into()),
    };
    let manifest: Value = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()
        .map_err(|error| error.to_string())?.get("https://pkgs.tailscale.com/stable/?mode=json")
        .send().await.map_err(|error| error.to_string())?.error_for_status()
        .map_err(|error| error.to_string())?.json().await.map_err(|error| error.to_string())?;
    let name = manifest["MSIs"][architecture].as_str().ok_or("The official Tailscale installer is unavailable")?;
    // Download and signature verification run inside a protected administrative
    // staging directory, so an unprivileged process cannot replace the MSI.
    let script = windows_tailscale_install_script(name, &uuid::Uuid::new_v4().simple().to_string())?;
    elevate(&script).await
}
#[cfg(target_os = "windows")]
async fn windows_tailscale_service_running() -> bool {
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", "[bool]((Get-Service -Name Tailscale -ErrorAction SilentlyContinue).Status -eq 'Running') | ConvertTo-Json -Compress"]);
    command.creation_flags(0x08000000);
    output(&mut command, 8).await.ok().is_some_and(|out| out.status.success() && serde_json::from_slice::<bool>(&out.stdout).unwrap_or(false))
}
#[cfg(target_os = "windows")]
async fn set_windows_unattended() -> Result<(), String> {
    let cli = tailscale_path().await.ok_or("Tailscale is no longer installed")?;
    if windows_unattended(&cli).await != Some(true) {
        let out = output(tailscale_command(&cli).args(["set", "--unattended=true"]), 15).await?;
        if !out.status.success() {
            return Err("Tailscale connected, but unattended access could not be enabled for this account. Check the Tailscale account policy and try again.".into());
        }
    }
    Ok(())
}
#[cfg(target_os = "windows")]
async fn ensure_windows_unattended() -> Result<(), String> {
    set_windows_unattended().await?;
    if tailscale_before_login_status(true).await != Some(true) {
        return Err("Tailscale did not confirm unattended system startup. Check its Windows service and account policy.".into());
    }
    Ok(())
}
async fn tailscale_connect() -> Result<SetupStatus, String> {
    let path = tailscale_path().await.ok_or("Tailscale installation is not available yet")?;
    // Only bare `up` preserves all existing preferences, including exit nodes
    // and DNS. Bound the CLI lifetime ourselves while the daemon retains login.
    let attempt = output(tailscale_command(&path).arg("up"), 8).await;
    let status = tailscale_setup_status().await?;
    if let Some(url) = &status.tailscale_auth_url { open_url(url).await?; }
    else if status.tailscale_state != "Running" {
        match attempt {
            Ok(out) if out.status.success() => {},
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stderr);
                if let Some(url) = text.split_whitespace().find(|value| value.starts_with("https://login.tailscale.com/") || value.starts_with("https://controlplane.tailscale.com/")) { open_url(url).await?; }
                else { return Err(format!("Tailscale could not start its login flow. {}", text.trim())); }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_daemon_install_uses_signed_vendor_msi_and_no_gui_launch() {
        let script = windows_tailscale_install_script("tailscale-setup-1.104.4-amd64.msi", &"a".repeat(32)).unwrap();
        assert!(script.contains("Get-AuthenticodeSignature -LiteralPath $msi"));
        assert!(script.find("$signature.Status -ne 'Valid'").unwrap() < script.find("$process=Start-Process").unwrap());
        assert!(script.contains("TS_NOLAUNCH=1"));
        assert!(script.contains("TS_UNATTENDEDMODE=always"));
        assert!(script.contains("Set-Service -Name Tailscale -StartupType Automatic"));
        assert!(script.contains("SetAccessRuleProtection($true,$false)"));
        assert!(script.contains("'S-1-5-18','S-1-5-32-544'"));
        assert!(script.contains("[Environment]::GetFolderPath('ProgramFiles')"));
        assert!(!script.contains("winget"));
        for bad in ["https://other.test/setup.msi", "../setup.msi", "setup.msi", "tailscale-setup-x';echo x;.msi", "tailscale-setup-x.msi\n"] {
            assert!(windows_tailscale_install_script(bad, &"a".repeat(32)).is_err(), "{bad}");
        }
        assert!(windows_tailscale_install_script("tailscale-setup-1.104.4-amd64.msi", "../../unsafe").is_err());
    }
    #[test]
    fn before_login_only_preserves_an_active_native_ssh_dependency_for_enabled_remote_access() {
        // The active standard service can use port 2222 even when a port-22
        // probe classifies the native endpoint as unavailable.
        assert!(prepare_existing_native_ssh(true, "unavailable", true));
        assert!(prepare_existing_native_ssh(true, "openssh", true));
        assert!(!prepare_existing_native_ssh(true, "unavailable", false));
        assert!(!prepare_existing_native_ssh(false, "openssh", true));
        assert!(!prepare_existing_native_ssh(true, "tailscale", true));
    }
    #[tokio::test]
    async fn ssh_target_validation_rejects_stale_nodes_and_allows_the_current_node_at_custom_ports() {
        assert!(validate_ssh_target(None, 2222, "100.80.0.17").await.is_ok());
        assert!(validate_ssh_target(Some("100.80.0.17"), 2222, "100.80.0.17").await.is_ok());
        assert!(validate_ssh_target(Some("100.90.0.23"), 2222, "100.80.0.17").await.is_err());
        assert!(validate_ssh_target(Some("192.168.1.42"), 22, "100.80.0.17").await.is_err());
        assert!(validate_ssh_target(None, 0, "100.80.0.17").await.is_err());
        assert!(validate_ssh_target(Some("-oProxyCommand=evil"), 22, "100.80.0.17").await.is_err());
    }
    #[cfg(unix)]
    #[test]
    fn elevation_rejects_user_writable_cli_ancestors_even_for_a_system_executable_symlink() {
        let root = std::env::temp_dir().join(format!("h-studio-ssh-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("cli");
        std::fs::write(&file, b"test").unwrap();
        assert!(administrative_cli_path(&file).is_err());
        // Canonicalize before checking and invoking; a mutable alias itself is
        // never used by the privileged command.
        let alias = root.join("system-cli");
        std::os::unix::fs::symlink("/bin/sh", &alias).unwrap();
        if let Ok(canonical) = administrative_cli_path(&alias) {
            assert_eq!(canonical, std::fs::canonicalize("/bin/sh").unwrap());
            assert_ne!(canonical, alias);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tailscale_ssh_detection_requires_keys_from_the_current_running_node() {
        let mut value = serde_json::json!({"BackendState":"Running","TailscaleIPs":["100.80.0.17"],"Self":{"TailscaleIPs":["100.80.0.17"],"sshHostKeys":["ssh-ed25519 AAAA"]}});
        assert!(advertises_tailscale_ssh(&value, "100.80.0.17"));
        assert!(!advertises_tailscale_ssh(&value, "100.90.0.23"));
        value["BackendState"] = "Stopped".into();
        assert!(!advertises_tailscale_ssh(&value, "100.80.0.17"));
        value["BackendState"] = "Running".into();
        value["Self"]["sshHostKeys"] = serde_json::json!([]);
        assert!(!advertises_tailscale_ssh(&value, "100.80.0.17"));
    }
    #[tokio::test]
    async fn ssh_probe_uses_the_selected_address_and_rejects_non_ssh_services() {
        use tokio::io::AsyncWriteExt;
        for (banner, expected) in [("SSH-2.0-OpenSSH_9.9\r\n", true), ("HTTP/1.1 200 OK\r\n", false)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let task = tokio::spawn(async move {
                let (mut client, _) = listener.accept().await.unwrap();
                client.write_all(banner.as_bytes()).await.unwrap();
            });
            assert_eq!(ssh_banner(&address.ip().to_string(), address.port()).await, expected);
            task.await.unwrap();
        }
        assert!(!ssh_banner("not-an-ip", 22).await);
    }
    #[test]
    fn startup_readiness_does_not_confuse_static_units_or_login_agents_with_boot_services() {
        assert_eq!(persistent_unit_state("enabled\n"), Some(true));
        assert_eq!(persistent_unit_state("enabled-runtime"), Some(false));
        assert_eq!(persistent_unit_state("disabled"), Some(false));
        assert_eq!(persistent_unit_state("alias"), None);
        assert_eq!(persistent_unit_state("static"), None);
        for label in ["com.tailscale.tailscaled", "homebrew.mxcl.tailscale"] {
            let path = macos_daemon_plist(label).unwrap();
            assert_eq!(path.parent(), Some(Path::new("/Library/LaunchDaemons")));
            assert_eq!(path.file_stem().unwrap(), label);
        }
        for label in [
            "io.tailscale.ipn.macsys",
            "gui/501/homebrew.mxcl.tailscale",
            "../LaunchAgents/homebrew.mxcl.tailscale",
        ] {
            assert!(macos_daemon_plist(label).is_none());
        }
    }
    #[test]
    fn unattended_readiness_uses_explicit_vendor_values_without_inventing_unknowns() {
        assert_eq!(
            unattended_preference(&serde_json::json!({"unattended":true})),
            Some(true)
        );
        assert_eq!(
            unattended_preference(&serde_json::json!({"unattended":false})),
            Some(false)
        );
        assert_eq!(
            unattended_preference(&serde_json::json!({"ForceDaemon":true})),
            Some(true)
        );
        assert_eq!(
            unattended_preference(&serde_json::json!({"ForceDaemon":false})),
            Some(false)
        );
        assert_eq!(
            unattended_preference(&serde_json::json!({"unattended":"true"})),
            None
        );
        assert_eq!(
            unattended_preference(&serde_json::json!({"WantRunning":true})),
            None
        );
        assert_eq!(unattended_preference(&serde_json::json!({})), None);
    }

    #[test]
    fn windows_ssh_setup_limits_the_extra_rule_to_tailscale_and_keeps_other_rules() {
        let script = windows_enable_ssh_script();
        assert!(script.contains("-Name HStudio-SSH-Tailscale"));
        assert!(script.contains("-Protocol TCP -LocalPort 22 -RemoteAddress '100.64.0.0/10' -InterfaceAlias $tailAliases -Action Allow -Profile Any"));
        assert!(script.contains("$tailAliases.Count -eq 0"));
        assert!(script.contains("Get-NetAdapter -IncludeHidden"));
        assert_eq!(script.matches("Remove-NetFirewallRule").count(), 2);
        assert!(script.contains("finally { if(!$existingDefaultRule)"));
        assert!(!script.contains("HStudio-SSH-Private"));
        let probe = windows_ssh_tailscale_probe_script();
        for check in [
            "$rule.Enabled -eq 'True'",
            "$rule.Direction -eq 'Inbound'",
            "$rule.Action -eq 'Allow'",
            "$rule.Profile -eq 'Any'",
            "$port.LocalPort -eq '22'",
            "$aliases.Count -eq $tailAliases.Count",
            "$tailRange -contains $ranges[0]",
        ] {
            assert!(probe.contains(check));
        }
        for mutating in [
            "New-NetFirewallRule",
            "Remove-NetFirewallRule",
            "Set-NetFirewallRule",
            "Start-Process",
            "RunAs",
        ] {
            assert!(!probe.contains(mutating));
        }
    }
    #[test]
    fn setup_status_includes_nullable_tailscale_firewall_readiness() {
        let status = SetupStatus {
            ssh_listening: true,
            ssh_installed: true,
            ssh_mode: "openssh".into(),
            ssh_error: None,
            ssh_setup_supported: true,
            ssh_tailscale_allowed: Some(false),
            platform: "windows".into(),
            tailscale_installed: true,
            tailscale_before_login: Some(true),
            tailscale_state: "Running".into(),
            tailscale_ip: Some("100.80.0.17".into()),
            tailscale_auth_url: None,
            tailscale_error: None,
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["sshTailscaleAllowed"], false);
        assert_eq!(json["sshMode"], "openssh");
        assert_eq!(json["tailscaleBeforeLogin"], true);
        let status = SetupStatus {
            ssh_tailscale_allowed: None,
            ..status
        };
        assert!(serde_json::to_value(&status).unwrap()["sshTailscaleAllowed"].is_null());
    }
    #[test]
    fn macos_app_binary_is_forced_into_cli_mode_for_passive_checks() {
        let command = tailscale_command(Path::new(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ));
        let cli = command
            .as_std()
            .get_envs()
            .find(|(name, _)| *name == "TAILSCALE_BE_CLI");
        assert_eq!(
            cli.and_then(|(_, value)| value),
            Some(std::ffi::OsStr::new("1"))
        );
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_daemon_commands_disable_the_guis_cached_tcp_fallback() {
        let command = tailscale_command(Path::new("/opt/homebrew/bin/tailscale"));
        assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), [std::ffi::OsStr::new("--socket=/var/run/tailscaled.socket")]);
        let command = tailscale_command(Path::new("/Applications/Tailscale.app/Contents/MacOS/Tailscale"));
        assert_eq!(command.as_std().get_args().count(), 0);
    }
    #[cfg(unix)]
    #[test]
    fn linux_install_authorizes_the_desktop_account_in_the_installation_script() {
        use std::process::Stdio;
        let operator = "desktop' $(printf injected)";
        let script = linux_tailscale_install_script(operator).unwrap();
        let authorization = script.lines().last().unwrap();
        // Execute just the operator authorization against a shell stub. This
        // proves the username reaches Tailscale as one literal argument, even
        // if an unusual account name contains shell metacharacters.
        let command = format!("tailscale() {{ printf '%s\\n' \"$@\"; }}\n{authorization}");
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &command])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("set\n--operator={operator}\n")
        );
        assert!(
            script.find("systemctl enable --now tailscaled").unwrap()
                < script.find("tailscale set --operator=").unwrap()
        );
        assert!(!script.contains("pkexec"));
        assert!(!script.contains("sudo"));
        for invalid in ["", "user\nother", "user\0other"] {
            assert!(linux_tailscale_install_script(invalid).is_err());
        }
    }
    #[test]
    fn login_status_uses_current_self_addresses_even_with_an_empty_top_level_list() {
        let value = serde_json::json!({"BackendState":"Running","TailscaleIPs":[],"Self":{"TailscaleIPs":["fd7a:115c:a1e0::1","100.80.0.17"]}});
        let (state, ip, _) = parse_tailscale_status(&value);
        assert_eq!(state, "Running");
        assert_eq!(ip.as_deref(), Some("100.80.0.17"));
        let (_, ip, _) = parse_tailscale_status(
            &serde_json::json!({"BackendState":"Running","TailscaleIPs":["192.168.1.42"]}),
        );
        assert!(ip.is_none());
        let (state, _, auth) = parse_tailscale_status(
            &serde_json::json!({"BackendState":"NeedsLogin","AuthURL":"https://login.tailscale.com/a/test"}),
        );
        assert_eq!(state, "NeedsLogin");
        assert!(auth.is_some());
    }
    #[test]
    fn stopped_or_stale_status_never_advertises_a_node_address() {
        for state in ["Stopped", "NeedsLogin", "Starting", "NeedsMachineAuth", "NoState"] {
            let (_, ip, _) = parse_tailscale_status(&serde_json::json!({"BackendState":state,"TailscaleIPs":["100.80.0.17"],"Self":{"TailscaleIPs":["100.80.0.17"]}}));
            assert!(ip.is_none(), "{state} retained a stale node address");
        }
        let (_, ip, _) = parse_tailscale_status(&serde_json::json!({"BackendState":"Running","TailscaleIPs":["100.80.0.17"],"Self":{"TailscaleIPs":["100.90.0.23"]}}));
        assert_eq!(ip.as_deref(), Some("100.90.0.23"));
        let (_, ip, _) = parse_tailscale_status(&serde_json::json!({"BackendState":"Running","TailscaleIPs":["100.80.0.17"],"Self":{"TailscaleIPs":[]}}));
        assert!(ip.is_none());
    }
    #[test]
    fn node_address_must_match_the_current_daemon_and_local_interface() {
        let adapters = vec!["100.80.0.17".into(), "100.90.0.23".into()];
        assert_eq!(verified_tailscale_address(Some("100.90.0.23"), &adapters).as_deref(), Some("100.90.0.23"));
        assert!(verified_tailscale_address(None, &adapters).is_none());
        assert!(verified_tailscale_address(Some("100.99.0.2"), &adapters).is_none());
        assert!(verified_tailscale_address(Some("192.168.1.42"), &["192.168.1.42".into()]).is_none());
    }
    #[test]
    fn tailnet_range_is_bounded() {
        for ip in ["100.64.0.1", "100.127.255.254"] {
            assert!(is_tail_ip(ip));
        }
        for ip in [
            "100.63.0.1",
            "100.128.0.1",
            "192.168.1.1",
            "100.64.0.1:22",
            "host",
        ] {
            assert!(!is_tail_ip(ip));
        }
    }
}
