//! Desktop-only setup for optional OS networking components.
use serde::Serialize;
use serde_json::Value;
use std::{path::PathBuf, time::Duration};
use tokio::process::Command;
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub ssh_listening: bool,
    pub ssh_installed: bool,
    pub platform: String,
    pub tailscale_installed: bool,
    pub tailscale_state: String,
    pub tailscale_ip: Option<String>,
    pub tailscale_auth_url: Option<String>,
    pub tailscale_error: Option<String>,
}
fn tailscale_path() -> Option<PathBuf> {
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
async fn output(command: &mut Command, timeout: u64) -> Result<std::process::Output, String> {
    command.kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(timeout), command.output())
        .await
        .map_err(|_| "The operation timed out. Check the system dialog and try again.".to_string())?
        .map_err(|e| e.to_string())
}
pub async fn tailscale_status() -> (bool, String, Option<String>, Option<String>, Option<String>) {
    let Some(path) = tailscale_path() else {
        return (false, "Not installed".into(), None, None, None);
    };
    match output(Command::new(path).args(["status", "--json"]), 8).await {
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
    Ok(SetupStatus {
        ssh_listening,
        ssh_installed,
        platform: std::env::consts::OS.into(),
        tailscale_installed,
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
        platform: std::env::consts::OS.into(),
        tailscale_installed,
        tailscale_state,
        tailscale_ip,
        tailscale_auth_url,
        tailscale_error,
    })
}
pub async fn setup_tailscale() -> Result<SetupStatus, String> {
    static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = SETUP.lock().await;
    if tailscale_path().is_none() {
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
    {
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
    #[cfg(target_os="windows")]
    let script="$ErrorActionPreference='Stop';if(!(Get-Service sshd -ErrorAction SilentlyContinue)){Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null};Set-Service sshd -StartupType Automatic;Start-Service sshd;if(!(Get-NetFirewallRule -Name LlamaDeck-SSH-Private -ErrorAction SilentlyContinue)){New-NetFirewallRule -Name LlamaDeck-SSH-Private -DisplayName 'SSH (private network)' -Direction Inbound -Protocol TCP -LocalPort 22 -Action Allow -Profile Private | Out-Null}";
    elevate(script).await?;
    connection_setup_status().await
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
        let script = r#"set -eu
. /etc/os-release
case "$ID" in
ubuntu|debian)
 case "${VERSION_CODENAME:-}" in ''|*[!a-z0-9]*) echo 'Unsupported distribution version' >&2; exit 1;; esac
 command -v curl >/dev/null || { echo 'Install curl using your package manager, then try again.' >&2; exit 1; }
 temp=$(mktemp -d); trap 'rm -rf "$temp"' EXIT
 curl --proto '=https' --tlsv1.2 -fsSL "https://pkgs.tailscale.com/stable/$ID/$VERSION_CODENAME.noarmor.gpg" -o "$temp/key.gpg"
 install -m 644 "$temp/key.gpg" /usr/share/keyrings/llama-deck-tailscale.gpg
 printf 'deb [signed-by=/usr/share/keyrings/llama-deck-tailscale.gpg] https://pkgs.tailscale.com/stable/%s %s main\n' "$ID" "$VERSION_CODENAME" > /etc/apt/sources.list.d/llama-deck-tailscale.list
 apt-get update -o Dir::Etc::sourcelist=sources.list.d/llama-deck-tailscale.list -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0
 DEBIAN_FRONTEND=noninteractive apt-get install -y tailscale
 ;;
fedora) curl --proto '=https' --tlsv1.2 -fsSL https://pkgs.tailscale.com/stable/fedora/tailscale.repo -o /etc/yum.repos.d/tailscale.repo; dnf install -y tailscale ;;
arch) pacman -S --needed --noconfirm tailscale ;;
*) echo 'Use the official Tailscale installer for this Linux distribution.' >&2; exit 1;;
esac
systemctl enable --now tailscaled
"#;
        elevate(script).await?;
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
        std::env::temp_dir().join(format!("llama-deck-tailscale-{}", uuid::Uuid::new_v4()));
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
    let path = tailscale_path().ok_or("Install Tailscale first, then check again")?;
    // No reset, route advertisement, exit node or SSH policy changes.
    #[allow(unused_mut)]
    let mut out = output(Command::new(&path).args(["up", "--timeout=5s"]), 12).await?;
    #[cfg(target_os = "linux")]
    if !out.status.success()
        && String::from_utf8_lossy(&out.stderr)
            .to_lowercase()
            .contains("access denied")
    {
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata(&path).map_err(|e| e.to_string())?.uid() != 0 {
            return Err("Use a system-installed Tailscale to authorize setup".into());
        }
        out = output(
            Command::new("/usr/bin/pkexec")
                .arg(&path)
                .args(["up", "--timeout=5s"]),
            120,
        )
        .await?;
    }
    let status = tailscale_setup_status().await?;
    if let Some(url) = &status.tailscale_auth_url {
        open_url(url).await?;
    } else if !out.status.success() && status.tailscale_state != "Running" {
        let text = String::from_utf8_lossy(&out.stderr);
        if let Some(url) = text.split_whitespace().find(|s| {
            s.starts_with("https://login.tailscale.com/")
                || s.starts_with("https://controlplane.tailscale.com/")
        }) {
            open_url(url).await?;
        } else {
            return Err(format!(
                "Tailscale could not start its login flow. {}",
                text.trim()
            ));
        }
    }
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
