//! Desktop-only setup for optional OS networking components.
#[cfg(any(target_os = "macos", test))]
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
    let paths = vec![
        PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale"),
        PathBuf::from("/usr/local/bin/tailscale"),
        PathBuf::from("/opt/homebrew/bin/tailscale"),
    ];
    #[cfg(target_os = "linux")]
    let paths = vec![
        PathBuf::from("/usr/bin/tailscale"),
        PathBuf::from("/usr/local/bin/tailscale"),
    ];
    paths.into_iter().find(|path| path.is_file())
}
fn tailscale_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    // The macOS app executable also provides the CLI. Explicit CLI mode keeps
    // passive status checks from launching its GUI or a system permission flow.
    command.env("TAILSCALE_BE_CLI", "1");
    command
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
                (true, state, ip, auth, None)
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
    let ip = value["TailscaleIPs"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            value["Self"]["TailscaleIPs"]
                .as_array()
                .into_iter()
                .flatten(),
        )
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
pub(crate) fn is_tail_ip(value: &str) -> bool {
    value
        .parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
}
#[tauri::command]
pub async fn connection_setup_status() -> Result<SetupStatus, String> {
    connection_setup_status_with_refresh(false).await
}
async fn connection_setup_status_with_refresh(
    _refresh_firewall: bool,
) -> Result<SetupStatus, String> {
    let ssh_listening = if let Ok(Ok(mut stream)) = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect("127.0.0.1:22"),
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
    };
    #[cfg(target_os = "linux")]
    let ssh_installed = std::path::Path::new("/usr/sbin/sshd").exists();
    #[cfg(target_os = "macos")]
    let ssh_installed = std::path::Path::new("/usr/sbin/sshd").exists();
    #[cfg(target_os = "windows")]
    let ssh_installed =
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32/OpenSSH/sshd.exe")
            .exists();
    let (tailscale_installed, tailscale_state, tailscale_ip, tailscale_auth_url, tailscale_error) =
        tailscale_status().await;
    #[cfg(target_os = "windows")]
    let ssh_tailscale_allowed = if tailscale_installed && tailscale_ip.is_some() {
        windows_ssh_tailscale_allowed(_refresh_firewall).await
    } else {
        None
    };
    #[cfg(not(target_os = "windows"))]
    let ssh_tailscale_allowed = None;
    Ok(SetupStatus {
        ssh_listening,
        ssh_installed,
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
pub async fn tailscale_setup_status() -> Result<SetupStatus, String> {
    let (tailscale_installed, tailscale_state, tailscale_ip, tailscale_auth_url, tailscale_error) =
        tailscale_status().await;
    Ok(SetupStatus {
        ssh_listening: false,
        ssh_installed: false,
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
    static CACHE: std::sync::OnceLock<
        tokio::sync::Mutex<Option<(std::time::Instant, Option<bool>)>>,
    > = std::sync::OnceLock::new();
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
    if let Some(path) = crate::branding::previous_tailscale_cli().await { return Some(path); }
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
    if !registered {
        return None;
    }
    [
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/opt/homebrew/opt/tailscale/bin/tailscale",
        "/usr/local/opt/tailscale/bin/tailscale",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| {
        if !path.is_file() {
            return false;
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if canonical.starts_with("/Applications/Tailscale.app") {
            return false;
        }
        // The GUI's CLI integration is a wrapper; it is not the separate
        // system daemon's CLI/profile even when it lives in /usr/local/bin.
        use std::io::Read;
        let mut prefix = [0; 4096];
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let Ok(length) = file.read(&mut prefix) else {
            return false;
        };
        !(prefix[..length].starts_with(b"#!")
            && String::from_utf8_lossy(&prefix[..length]).contains("Tailscale.app"))
    })
}
#[cfg(target_os = "macos")]
async fn tailscale_before_login_probe() -> Option<bool> {
    tailscale_path().await?;
    Some(macos_daemon_cli().await.is_some())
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
    let status = connection_setup_status().await?;
    let configured_tailscale = status.tailscale_installed && status.tailscale_ip.is_some();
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
        if status.ssh_installed && status.ssh_listening {
            let socket_startup = system_unit_enabled("ssh.socket").await == Some(true)
                || system_unit_enabled("sshd.socket").await == Some(true);
            if !socket_startup {
                for unit in ["ssh.service", "sshd.service"] {
                    if let Some(enabled) = system_unit_enabled(unit).await {
                        if !enabled {
                            if let Some(canonical) = canonical_system_unit(unit).await {
                                units.push(canonical);
                            }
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
            && status.ssh_listening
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
pub async fn setup_tailscale() -> Result<SetupStatus, String> {
    static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SETUP.lock().await;
    if tailscale_path().await.is_none() {
        let status = install_tailscale().await?;
        if !status.tailscale_installed {
            return Ok(status);
        }
    }
    let status = tailscale_setup_status().await?;
    if status.tailscale_state == "Running" && status.tailscale_ip.is_some() {
        return Ok(status);
    }
    #[cfg(target_os = "macos")]
    if macos_daemon_cli().await.is_none() {
        // The GUI owns the network extension and its macOS authorization prompt.
        output(
            Command::new("/usr/bin/open").args(["-a", "/Applications/Tailscale.app"]),
            15,
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(600)).await;
        let status = tailscale_setup_status().await?;
        if matches!(status.tailscale_state.as_str(), "Unavailable" | "NoState") {
            // macOS may still be waiting for the network-extension prompt.
            // Keep the user-requested setup pending; status polling resumes the
            // login flow when the daemon becomes available.
            return Ok(status);
        }
    }
    tailscale_connect().await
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
pub async fn enable_ssh_server() -> Result<SetupStatus, String> {
    #[cfg(target_os="linux")]
    let script="set -eu; if ! command -v sshd >/dev/null 2>&1 && [ ! -x /usr/sbin/sshd ]; then if command -v apt-get >/dev/null; then apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y openssh-server; elif command -v dnf >/dev/null; then dnf install -y openssh-server; elif command -v pacman >/dev/null; then pacman -S --needed --noconfirm openssh; else echo 'Install OpenSSH Server using your distribution package manager.' >&2; exit 1; fi; fi; ssh-keygen -A; if systemctl list-unit-files ssh.service --no-legend | grep -q ssh.service; then systemctl enable --now ssh.service; else systemctl enable --now sshd.service; fi";
    #[cfg(target_os = "macos")]
    let script = "/usr/sbin/systemsetup -setremotelogin on";
    #[cfg(target_os = "windows")]
    let script = windows_enable_ssh_script();
    elevate(script).await?;
    connection_setup_status_with_refresh(true).await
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
fn windows_enable_ssh_script() -> &'static str {
    // Keep existing firewall rules intact; only this app-owned rule is repaired.
    // It allows TCP/22 solely on the tailnet adapter and only from tailnet IPv4.
    concat!(
        "$ErrorActionPreference='Stop';",
        "if(!(Get-Service sshd -ErrorAction SilentlyContinue)){Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null};",
        "Set-Service sshd -StartupType Automatic;Start-Service sshd;",
        "if(!(Get-NetFirewallRule -Name HStudio-SSH-Private -ErrorAction SilentlyContinue)){New-NetFirewallRule -Name HStudio-SSH-Private -DisplayName 'SSH (private network)' -Direction Inbound -Protocol TCP -LocalPort 22 -Action Allow -Profile Private | Out-Null};",
        "$tailAliases = @(Get-NetAdapter -IncludeHidden -ErrorAction Stop | Where-Object { $_.InterfaceDescription -match '^Tailscale(?:\\b|$)' } | Select-Object -ExpandProperty Name -Unique);",
        "if($tailAliases.Count -gt 0){",
        "Get-NetFirewallRule -Name HStudio-SSH-Tailscale -ErrorAction SilentlyContinue | Remove-NetFirewallRule;",
        "New-NetFirewallRule -Name HStudio-SSH-Tailscale -DisplayName 'H Studio SSH (Tailscale)' -Direction Inbound -Protocol TCP -LocalPort 22 -RemoteAddress '100.64.0.0/10' -InterfaceAlias $tailAliases -Action Allow -Profile Any | Out-Null}",
    )
}
#[cfg(any(target_os = "windows", test))]
fn windows_ssh_tailscale_probe_script() -> String {
    format!(
        r#"$ErrorActionPreference='Stop'
{WINDOWS_TAILSCALE_ADAPTERS}
if($tailAliases.Count -eq 0) {{ 'null'; exit 0 }}
$rule = Get-NetFirewallRule -PolicyStore ActiveStore -Name HStudio-SSH-Tailscale -ErrorAction SilentlyContinue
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
    static CACHE: std::sync::OnceLock<
        tokio::sync::Mutex<Option<(std::time::Instant, Option<bool>)>>,
    > = std::sync::OnceLock::new();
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
    {
        match output(
            Command::new("winget.exe").args([
                "install",
                "--exact",
                "--id",
                "Tailscale.Tailscale",
                "--accept-source-agreements",
                "--accept-package-agreements",
            ]),
            600,
        )
        .await
        {
            Ok(out) if out.status.success() => {}
            _ => {
                open_url("https://tailscale.com/download/windows").await?;
            }
        }
    }
    #[cfg(target_os = "macos")]
    install_macos_tailscale().await?;
    tailscale_setup_status().await
}
#[cfg(any(target_os = "linux", test))]
fn linux_tailscale_install_script(operator: &str) -> Result<String, String> {
    if operator.is_empty() || operator.contains(['\0', '\n', '\r']) {
        return Err("Could not identify the desktop account for Tailscale".into());
    }
    let script = r#"set -eu
. /etc/os-release
case "$ID" in
ubuntu|debian)
 case "${VERSION_CODENAME:-}" in ''|*[!a-z0-9]*) echo 'Unsupported distribution version' >&2; exit 1;; esac
 command -v curl >/dev/null || { echo 'Install curl using your package manager, then try again.' >&2; exit 1; }
 temp=$(mktemp -d); trap 'rm -rf "$temp"' EXIT
 curl --proto '=https' --tlsv1.2 -fsSL "https://pkgs.tailscale.com/stable/$ID/$VERSION_CODENAME.noarmor.gpg" -o "$temp/key.gpg"
 install -m 644 "$temp/key.gpg" /usr/share/keyrings/h-studio-tailscale.gpg
 printf 'deb [signed-by=/usr/share/keyrings/h-studio-tailscale.gpg] https://pkgs.tailscale.com/stable/%s %s main\n' "$ID" "$VERSION_CODENAME" > /etc/apt/sources.list.d/h-studio-tailscale.list
 apt-get update -o Dir::Etc::sourcelist=sources.list.d/h-studio-tailscale.list -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0
 DEBIAN_FRONTEND=noninteractive apt-get install -y tailscale
 ;;
fedora) curl --proto '=https' --tlsv1.2 -fsSL https://pkgs.tailscale.com/stable/fedora/tailscale.repo -o /etc/yum.repos.d/tailscale.repo; dnf install -y tailscale ;;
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
#[cfg(target_os = "macos")]
async fn install_macos_tailscale() -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let manifest: Value = client
        .get("https://pkgs.tailscale.com/stable/?mode=json")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let name = manifest["MacZips"]["universal-package"]
        .as_str()
        .ok_or("The official Tailscale installer is unavailable")?;
    if !name.starts_with("Tailscale-")
        || !name.ends_with("-macos.pkg")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("Invalid Tailscale installer name".into());
    }
    let directory =
        std::env::temp_dir().join(format!("h-studio-tailscale-{}", uuid::Uuid::new_v4()));
    crate::agent_providers::private_directory(&directory)?;
    let path = directory.join(name);
    let result = async {
        use futures_util::StreamExt;
        let response = client
            .get(format!("https://pkgs.tailscale.com/stable/{name}"))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        if response
            .content_length()
            .is_some_and(|n| n > 128 * 1024 * 1024)
        {
            return Err("The Tailscale installer exceeds its size limit".into());
        }
        let mut chunks = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            if bytes.len() + chunk.len() > 128 * 1024 * 1024 {
                return Err("The Tailscale installer exceeds its size limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        crate::remote::secure_write(&path, &bytes)?;
        let signature = output(
            Command::new("/usr/sbin/pkgutil")
                .arg("--check-signature")
                .arg(&path),
            30,
        )
        .await?;
        if !signature.status.success()
            || !String::from_utf8_lossy(&signature.stdout)
                .to_lowercase()
                .contains("developer id installer: tailscale inc")
        {
            return Err("The Tailscale installer signature could not be verified".into());
        }
        let assessment = output(
            Command::new("/usr/sbin/spctl")
                .args(["--assess", "--type", "install"])
                .arg(&path),
            45,
        )
        .await?;
        if !assessment.status.success() {
            return Err("macOS did not accept the signed Tailscale installer".into());
        }
        open_url(&path.to_string_lossy()).await
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&directory);
    } else {
        tokio::spawn(async move {
            // Keep the package available while macOS Installer finishes.
            tokio::time::sleep(Duration::from_secs(3600)).await;
            let _ = tokio::fs::remove_dir_all(directory).await;
        });
    }
    result
}
async fn tailscale_connect() -> Result<SetupStatus, String> {
    let path = tailscale_path().await.ok_or("Tailscale installation is not available yet")?;
    // Only bare `up` preserves all existing preferences, including exit nodes
    // and DNS. Bound the CLI lifetime ourselves while the daemon retains login.
    #[allow(unused_mut)]
    let mut attempt = output(tailscale_command(&path).arg("up"), 8).await;
    #[cfg(target_os = "linux")]
    if attempt.as_ref().is_ok_and(|out| !out.status.success() && String::from_utf8_lossy(&out.stderr).to_lowercase().contains("access denied")) {
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(&path).map_err(|e| e.to_string())?.uid() != 0 {
            return Err("Use a system-installed Tailscale to authorize setup".into());
        }
        let user = desktop_account().await?;
        let authorization = output(Command::new("/usr/bin/pkexec").arg(&path).arg("set").arg(format!("--operator={user}")), 120).await?;
        if !authorization.status.success() {
            return Err(format!("Tailscale authorization did not complete. {}", String::from_utf8_lossy(&authorization.stderr).trim()));
        }
        attempt = output(tailscale_command(&path).arg("up"), 8).await;
    }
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

pub(crate) async fn setup_tailscale_before_login(resources: &Path) -> Result<SetupStatus, String> {
    #[cfg(target_os = "macos")]
    if macos_daemon_cli().await.is_none() || macos_tailscale::managed_cli().await.is_some() {
        let result = macos_tailscale::ensure(resources).await?;
        if !result.connected { return Err("Tailscale sign-in did not finish".into()); }
        // Refresh the passive capability cache after explicit installation.
        let _ = tailscale_before_login_status(true).await;
        return tailscale_setup_status().await;
    }
    let status = setup_tailscale().await?;
    let _ = resources;
    Ok(status)
}

#[tauri::command]
pub async fn public_ip() -> Result<String, String> {
    static CACHE: std::sync::OnceLock<tokio::sync::Mutex<Option<(std::time::Instant, String)>>> =
        std::sync::OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| tokio::sync::Mutex::new(None))
        .lock()
        .await;
    if let Some((time, ip)) = &*cache {
        if time.elapsed() < Duration::from_secs(300) {
            return Ok(ip.clone());
        }
    }
    let ip = fetch_public_ip().await?;
    *cache = Some((std::time::Instant::now(), ip.clone()));
    Ok(ip)
}
async fn fetch_public_ip() -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|e| e.to_string())?;
    let text = client
        .get("https://api.ipify.org")
        .send()
        .await
        .map_err(|_| "Cannot detect the public IP. Enter it manually.")?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let ip = text
        .trim()
        .parse::<std::net::Ipv4Addr>()
        .map_err(|_| "Invalid public IP response")?;
    if ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || is_tail_ip(&ip.to_string())
    {
        return Err("No public IPv4 address was detected".into());
    }
    Ok(ip.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(script.contains("$tailAliases.Count -gt 0"));
        assert!(script.contains("Get-NetAdapter -IncludeHidden"));
        assert_eq!(script.matches("Remove-NetFirewallRule").count(), 1);
        let removal = script.split("Remove-NetFirewallRule").next().unwrap();
        assert!(removal.ends_with(
            "Get-NetFirewallRule -Name HStudio-SSH-Tailscale -ErrorAction SilentlyContinue | "
        ));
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
