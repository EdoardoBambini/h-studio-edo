//! Optional, app-managed Tailscale system daemon for macOS.
//! Only an explicit setup action calls `ensure`; discovery is read-only.
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};
#[cfg(target_os = "macos")]
use std::time::Duration;
#[cfg(target_os = "macos")]
use tokio::process::Command;

pub(crate) const LABEL: &str = "com.hstudio.tailscaled";
pub(crate) const ROOT: &str = "/Library/Application Support/hStudio/Tailscale";
pub(crate) const PLIST: &str = "/Library/LaunchDaemons/com.hstudio.tailscaled.plist";
pub(crate) const CLI: &str = "/Library/Application Support/hStudio/Tailscale/bin/tailscale";
const DAEMON: &str = "/Library/Application Support/hStudio/Tailscale/bin/tailscaled";
const SOCKET: &str = "/var/run/tailscaled.socket";
#[cfg(target_os = "macos")]
pub(crate) fn daemon_socket_exists() -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::symlink_metadata(SOCKET).is_ok_and(|value| value.file_type().is_socket())
}
const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
#[cfg(target_os = "macos")]
pub(crate) struct SetupOutcome {
    pub connected: bool,
    pub address: Option<String>,
    pub previous_address: Option<String>,
    pub address_changed: bool,
}
#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    platform: String,
    arch: String,
    version: String,
    commit: String,
    files: BTreeMap<String, String>,
}
struct CancelSetup {
    path: PathBuf,
    complete: bool,
}
impl Drop for CancelSetup {
    fn drop(&mut self) {
        if !self.complete {
            let _ = std::fs::write(&self.path, b"1");
        }
    }
}
struct VerifiedRuntime {
    directory: PathBuf,
    manifest: Vec<u8>,
    files: BTreeMap<String, String>,
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn plain_file(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot inspect Tailscale runtime: {e}"))?;
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return Err("Tailscale runtime files must be regular files within their size limit".into());
    }
    std::fs::read(path).map_err(|e| format!("Cannot read Tailscale runtime: {e}"))
}
#[cfg(test)]
fn verify_runtime(directory: &Path) -> Result<VerifiedRuntime, String> {
    verify_runtime_with_digest(directory, None)
}
fn verify_runtime_with_digest(
    directory: &Path,
    expected_manifest: Option<&str>,
) -> Result<VerifiedRuntime, String> {
    let manifest = plain_file(&directory.join("runtime-manifest.json"))?;
    if expected_manifest.is_some_and(|expected| sha(&manifest) != expected) {
        return Err("The Tailscale runtime manifest does not match this app build".into());
    }
    if manifest.len() > 1024 * 1024 {
        return Err("Tailscale runtime manifest is too large".into());
    }
    let value: Manifest =
        serde_json::from_slice(&manifest).map_err(|_| "Invalid bundled Tailscale manifest")?;
    if value.schema != 1
        || value.platform != "darwin"
        || value.arch != "arm64"
        || value.version.is_empty()
        || !value
            .version
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.')
        || value.commit.len() != 40
        || !value.commit.bytes().all(|b| b.is_ascii_hexdigit())
        || !value.files.contains_key("tailscale")
        || !value.files.contains_key("tailscaled")
        || !value.files.contains_key("LICENSE")
        || value.files.len() > 256
    {
        return Err("The bundled Tailscale runtime does not match this app".into());
    }
    for (name, expected) in &value.files {
        let relative = Path::new(name);
        if name.is_empty()
            || relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || name.contains(['\\', '\n', '\r', '\0'])
            || !valid_hash(expected)
        {
            return Err("Invalid Tailscale runtime manifest path or checksum".into());
        }
        // Every component is checked so a license directory cannot redirect a
        // read outside the bundled runtime through a symbolic link.
        let mut current = directory.to_path_buf();
        for part in relative.components() {
            current.push(part);
            if std::fs::symlink_metadata(&current)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
            {
                return Err("Bundled Tailscale files must not be symbolic links".into());
            }
        }
        let bytes = plain_file(&directory.join(relative))?;
        if sha(&bytes) != expected.to_lowercase() {
            return Err(format!("Bundled Tailscale verification failed: {name}"));
        }
        if matches!(name.as_str(), "tailscale" | "tailscaled")
            && (bytes.len() < 32
                || bytes[..4] != [0xcf, 0xfa, 0xed, 0xfe]
                || bytes[4..8] != [0x0c, 0, 0, 1])
        {
            return Err(
                "The Tailscale runtime must contain native Apple Silicon executables".into(),
            );
        }
    }
    Ok(VerifiedRuntime {
        directory: directory.to_path_buf(),
        manifest,
        files: value.files,
    })
}
#[cfg(target_os = "macos")]
fn runtime_root(resources: &Path) -> Result<PathBuf, String> {
    let candidates = [
        resources.join("tailscale"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/tailscale"),
    ];
    candidates.into_iter().find(|path| path.join("runtime-manifest.json").is_file())
        .ok_or_else(|| "The app's Tailscale system runtime is missing. Rebuild the app with its bundled Tailscale runtime.".into())
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn path_quote(path: &Path) -> Result<String, String> {
    let value = path.to_str().ok_or("Tailscale paths must be valid UTF-8")?;
    if !path.is_absolute() || value.contains(['\0', '\r', '\n']) {
        return Err("Invalid absolute Tailscale path".into());
    }
    Ok(quote(value))
}
fn plist() -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{DAEMON}</string><string>--state={ROOT}/state/tailscaled.state</string><string>--socket={SOCKET}</string></array>
<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>
<key>WorkingDirectory</key><string>{ROOT}</string>
<key>StandardOutPath</key><string>{ROOT}/tailscaled.log</string>
<key>StandardErrorPath</key><string>{ROOT}/tailscaled.log</string>
<key>EnvironmentVariables</key><dict><key>HOME</key><string>/var/root</string></dict>
</dict></plist>
"##
    )
}
fn allowed_gui(path: &Path) -> bool {
    [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/TailscaleApp",
    ]
    .iter()
    .any(|value| path == Path::new(value))
}

#[cfg(target_os = "macos")]
pub(crate) async fn managed_cli() -> Option<PathBuf> {
    managed_cli_at(Path::new(ROOT)).await
}
#[cfg(target_os = "macos")]
async fn managed_cli_at(root: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let parent = root.parent()?;
    let cli = root.join("bin/tailscale");
    let daemon = root.join("bin/tailscaled");
    for path in [
        Path::new("/Library/Application Support"),
        parent,
        root,
        Path::new(PLIST),
        &cli,
        &daemon,
    ] {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 || metadata.file_type().is_symlink()
        {
            return None;
        }
    }
    let registered = super::output(
        Command::new("/bin/launchctl").args(["print", &format!("system/{LABEL}")]),
        5,
    )
    .await
    .ok()?;
    let text = String::from_utf8_lossy(&registered.stdout);
    (registered.status.success()
        && text.contains("state = running")
        && text.contains(daemon.to_str()?))
    .then_some(cli)
}
#[cfg(target_os = "macos")]
async fn cli_status(path: &Path) -> Option<Value> {
    let mut command = super::tailscale_command(path);
    command.args(["status", "--json"]);
    let output = super::output(&mut command, 8).await.ok()?;
    serde_json::from_slice(&output.stdout).ok()
}
#[cfg(target_os = "macos")]
async fn gui_state() -> Option<(PathBuf, Value)> {
    let path = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
    if !path.is_file() {
        return None;
    }
    cli_status(&path).await.map(|value| (path, value))
}
#[cfg(target_os = "macos")]
async fn current_account() -> Result<(String, String), String> {
    let uid = super::output(Command::new("/usr/bin/id").arg("-u"), 5).await?;
    let user = super::output(Command::new("/usr/bin/id").arg("-un"), 5).await?;
    let uid = String::from_utf8(uid.stdout)
        .map_err(|_| "Cannot determine the desktop account")?
        .trim()
        .to_owned();
    let user = String::from_utf8(user.stdout)
        .map_err(|_| "Cannot determine the desktop account")?
        .trim()
        .to_owned();
    if !uid.bytes().all(|byte| byte.is_ascii_digit())
        || uid.is_empty()
        || uid == "0"
        || user.is_empty()
        || user.contains(['\0', '\n', '\r'])
    {
        return Err("Set up Tailscale from the signed-in desktop account".into());
    }
    Ok((uid, user))
}
fn install_script(
    runtime: &VerifiedRuntime,
    transaction: &str,
    uid: &str,
    user: &str,
    gui: Option<&Path>,
    restore_gui: bool,
) -> Result<String, String> {
    use base64::Engine;
    if transaction.len() != 32
        || !transaction.bytes().all(|byte| byte.is_ascii_hexdigit())
        || uid.is_empty()
        || !uid.bytes().all(|byte| byte.is_ascii_digit())
        || uid == "0"
        || user.is_empty()
        || user.contains(['\0', '\r', '\n'])
        || gui.is_some_and(|path| !allowed_gui(path))
    {
        return Err("Invalid Tailscale system setup request".into());
    }
    let stage = format!("{ROOT}/.setup-{transaction}");
    let mut script = format!(
        r##"set -eu
ROOT={root}
PLIST={plist}
CLI={cli}
STAGE={stage}
LABEL={label}
DESKTOP_UID={uid}
PARENT_PID={pid}
GUI={gui}
RESTORE_GUI={restore}
CHANGED=0
COMMITTED=0
HAD_BIN=0
HAD_PLIST=0
HAD_STATE=0
NEW_BIN=0
NEW_PLIST=0
GUI_STOPPED=0
WAS_REGISTERED=0
parent_alive() {{
 /bin/kill -0 "$PARENT_PID" >/dev/null 2>&1 && [ "$(/bin/ps -p "$PARENT_PID" -o uid= | /usr/bin/tr -d ' ')" = "$DESKTOP_UID" ]
}}
parent_alive || {{ echo 'Tailscale setup was cancelled before authorization completed.' >&2; exit 1; }}
/bin/launchctl print "system/$LABEL" >/dev/null 2>&1 && WAS_REGISTERED=1 || true
# Never replace another installation or follow a user-controlled install path.
for item in '/Library/Application Support' '/Library/Application Support/hStudio' "$ROOT" /Library/LaunchDaemons; do
 if [ -L "$item" ]; then echo 'Refusing a symbolic-link installation directory.' >&2; exit 1; fi
 if [ -e "$item" ]; then
  [ "$(/usr/bin/stat -f %u "$item")" = 0 ] || {{ echo 'Tailscale system paths must belong to root.' >&2; exit 1; }}
  mode=$(/usr/bin/stat -f %Lp "$item")
  case "$mode" in *[2367][0-7]|*[0-7][2367]) echo 'Tailscale system paths must not be group/world writable.' >&2; exit 1;; esac
 fi
done
for job in com.tailscale.tailscaled homebrew.mxcl.tailscale; do
 if /bin/launchctl print "system/$job" >/dev/null 2>&1; then echo 'An existing Tailscale system service is already installed. Use that service instead.' >&2; exit 1; fi
done
[ ! -e "$STAGE" ] && [ ! -L "$STAGE" ] || {{ echo 'Tailscale setup transaction already exists.' >&2; exit 1; }}
/usr/bin/install -d -o root -g wheel -m 755 "$ROOT" "$STAGE" "$STAGE/new-bin"
# State remains root-only and is retained on failed setup, updates and rollback.
[ ! -L "$ROOT/bin" ] && [ ! -L "$PLIST" ] && [ ! -L "$ROOT/tailscaled.log" ] && [ ! -L "$ROOT/state/tailscaled.state" ] || {{ echo 'Refusing a symbolic-link system runtime.' >&2; exit 1; }}
[ ! -L "$ROOT/state" ] || {{ echo 'Refusing a symbolic-link state directory.' >&2; exit 1; }}
/usr/bin/install -d -o root -g wheel -m 700 "$ROOT/state"
run_gui() {{
 [ -n "$GUI" ] || return 0
 bounded_command /bin/launchctl asuser "$DESKTOP_UID" /usr/bin/sudo -u "#$DESKTOP_UID" /usr/bin/env TAILSCALE_BE_CLI=1 "$GUI" "$@"
}}
# Every daemon call is bounded even if its local HTTP handler stalls.
bounded_command() (
 trap - EXIT
 client=''
 watchdog=''
 cleanup_cli() {{
  [ -z "$client" ] || /bin/kill -KILL "$client" >/dev/null 2>&1 || true
  [ -z "$watchdog" ] || /bin/kill "$watchdog" >/dev/null 2>&1 || true
 }}
 trap cleanup_cli EXIT
 "$@" > "$STAGE/cli.out" 2> "$STAGE/cli.err" &
 client=$!
 (
  trap - EXIT
  timer=''
  trap '[ -z "$timer" ] || /bin/kill "$timer" >/dev/null 2>&1 || true; exit 0' TERM INT HUP
  /bin/sleep 8 & timer=$!; wait "$timer" || exit 0
  /bin/kill "$client" >/dev/null 2>&1 || true
  /bin/sleep 1 & timer=$!; wait "$timer" || exit 0
  /bin/kill -KILL "$client" >/dev/null 2>&1 || true
 ) >/dev/null 2>&1 &
 watchdog=$!
 result=0
 wait "$client" || result=$?
 client=''
 /bin/kill "$watchdog" >/dev/null 2>&1 || true
 wait "$watchdog" 2>/dev/null || true
 watchdog=''
 /bin/cat "$STAGE/cli.out"
 exit "$result"
)
bounded_cli() {{ bounded_command "$CLI" --socket=/var/run/tailscaled.socket "$@"; }}
cleanup() {{
 result=$?
 if [ "$COMMITTED" != 1 ] && [ "$CHANGED" = 1 ]; then
  /bin/launchctl bootout "system/$LABEL" >/dev/null 2>&1 || true
  [ "$NEW_BIN" != 1 ] || /bin/rm -rf "$ROOT/bin"
  [ "$HAD_BIN" != 1 ] || /bin/mv "$STAGE/old-bin" "$ROOT/bin"
  [ "$NEW_PLIST" != 1 ] || /bin/rm -f "$PLIST"
  [ "$HAD_PLIST" != 1 ] || /bin/mv "$STAGE/old.plist" "$PLIST"
  [ "$HAD_STATE" != 1 ] || /usr/bin/install -o root -g wheel -m 600 "$STAGE/old.state" "$ROOT/state/tailscaled.state"
  if [ "$WAS_REGISTERED" = 1 ] && [ -f "$PLIST" ]; then /bin/launchctl bootstrap system "$PLIST" >/dev/null 2>&1 || true; fi
 fi
 if [ "$COMMITTED" != 1 ] && [ "$GUI_STOPPED" = 1 ]; then
  # Bare up preserves the previous profile's DNS, routes and exit-node choices.
  run_gui up >/dev/null 2>&1 || true
 fi
 /bin/rm -rf "$STAGE"
 exit "$result"
}}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
"##,
        root = quote(ROOT),
        plist = quote(PLIST),
        cli = quote(CLI),
        stage = quote(&stage),
        label = quote(LABEL),
        uid = quote(uid),
        pid = std::process::id(),
        gui = gui
            .map(path_quote)
            .transpose()?
            .unwrap_or_else(|| "''".into()),
        restore = if restore_gui { 1 } else { 0 },
    );
    // Build paths and expected digests in Rust. Root verifies the copied bytes,
    // so a resource changed after app-side verification is never executed.
    for (name, digest) in &runtime.files {
        let destination = PathBuf::from(&stage).join("new-bin").join(name);
        if let Some(parent) = destination.parent() {
            script.push_str(&format!(
                "/usr/bin/install -d -o root -g wheel -m 755 {}\n",
                path_quote(parent)?
            ));
        }
        script.push_str(&format!("/usr/bin/install -o root -g wheel -m {} {} {}\n[ \"$(/usr/bin/shasum -a 256 {} | /usr/bin/awk '{{print $1}}')\" = {} ] || {{ echo 'Tailscale runtime changed during installation.' >&2; exit 1; }}\n",
            if matches!(name.as_str(), "tailscale" | "tailscaled") {"755"} else {"644"}, path_quote(&runtime.directory.join(name))?, path_quote(&destination)?, path_quote(&destination)?, quote(&digest.to_lowercase())));
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&runtime.manifest);
    script.push_str(&format!("/usr/bin/printf '%s' {} | /usr/bin/base64 -d > \"$STAGE/new-bin/runtime-manifest.json\"\n/usr/sbin/chown root:wheel \"$STAGE/new-bin/runtime-manifest.json\"\n/bin/chmod 644 \"$STAGE/new-bin/runtime-manifest.json\"\n", quote(&encoded)));
    let encoded = base64::engine::general_purpose::STANDARD.encode(plist());
    script.push_str(&format!(r##"
/usr/bin/printf '%s' {encoded} | /usr/bin/base64 -d > "$STAGE/new.plist"
/usr/bin/plutil -lint "$STAGE/new.plist" >/dev/null
# An unrelated manually-started daemon must not be reconfigured or replaced.
if [ "$WAS_REGISTERED" != 1 ] && [ -S '/var/run/tailscaled.socket' ]; then
 echo 'Another Tailscale system daemon is already using its control socket.' >&2; exit 1
fi
# Stop the desktop tunnel only after all new installation files are verified.
parent_alive || {{ echo 'Tailscale setup was cancelled.' >&2; exit 1; }}
if [ "$RESTORE_GUI" = 1 ]; then GUI_STOPPED=1; run_gui down; fi
CHANGED=1
/bin/launchctl bootout "system/$LABEL" >/dev/null 2>&1 || true
if [ -f "$ROOT/state/tailscaled.state" ]; then /usr/bin/install -o root -g wheel -m 600 "$ROOT/state/tailscaled.state" "$STAGE/old.state"; HAD_STATE=1;
fi
if [ -e "$ROOT/bin" ]; then [ ! -L "$ROOT/bin" ] || exit 1; /bin/mv "$ROOT/bin" "$STAGE/old-bin"; HAD_BIN=1; fi
if [ -e "$PLIST" ]; then [ ! -L "$PLIST" ] || exit 1; /bin/mv "$PLIST" "$STAGE/old.plist"; HAD_PLIST=1; fi
/bin/mv "$STAGE/new-bin" "$ROOT/bin"; NEW_BIN=1
/usr/bin/install -o root -g wheel -m 644 "$STAGE/new.plist" "$PLIST"; NEW_PLIST=1
/usr/bin/touch "$ROOT/tailscaled.log"
/usr/sbin/chown root:wheel "$ROOT/tailscaled.log"
/bin/chmod 600 "$ROOT/tailscaled.log"
/bin/launchctl enable "system/$LABEL"
/bin/launchctl bootstrap system "$PLIST"
# Grant only this desktop account the daemon's standard operator role.
ready=0
ready_deadline=$(( $(/bin/date +%s) + 30 ))
while [ "$(/bin/date +%s)" -lt "$ready_deadline" ]; do
 if bounded_cli set --operator={operator} >/dev/null 2>&1; then ready=1; break; fi
 /bin/sleep 1
done
[ "$ready" = 1 ] || {{ echo 'Tailscale did not open its local control socket.' >&2; exit 1; }}
/usr/bin/install -o "#$DESKTOP_UID" -g wheel -m 600 /dev/null "$STAGE/cancel"
/usr/bin/touch "$STAGE/ready"
# The app opens login as the desktop user. Keep this same authorization alive
# for a bounded rollback if sign-in is cancelled or never completes.
login_deadline=$(( $(/bin/date +%s) + 300 ))
while [ "$(/bin/date +%s)" -lt "$login_deadline" ]; do
 if ! parent_alive || [ "$(/usr/bin/head -c 1 "$STAGE/cancel")" = 1 ]; then echo 'Tailscale setup was cancelled; the previous connection was restored.' >&2; exit 1; fi
 state=$(bounded_cli status --json 2>/dev/null | /usr/bin/plutil -extract BackendState raw -o - - 2>/dev/null || true)
 if [ "$state" = Running ]; then COMMITTED=1; exit 0; fi
 /bin/sleep 1
done
echo 'Tailscale sign-in did not finish. The previous connection was restored.' >&2
exit 1
"##, encoded=quote(&encoded), operator=quote(user)));
    Ok(script)
}

#[cfg(target_os = "macos")]
async fn open_auth(status: &Value, opened: &mut String) -> Result<(), String> {
    let (_, _, auth) = super::parse_tailscale_status(status);
    if let Some(auth) = auth {
        let parsed = url::Url::parse(&auth).map_err(|_| "Invalid Tailscale login URL")?;
        if parsed.scheme() != "https"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err("Invalid Tailscale login URL".into());
        }
        if *opened != auth {
            super::open_url(&auth).await?;
            *opened = auth;
        }
    }
    Ok(())
}
#[cfg(target_os = "macos")]
async fn connect_existing(
    cli: &Path,
    gui: Option<&Path>,
    gui_running: bool,
) -> Result<Option<String>, String> {
    if gui_running {
        let path = gui.ok_or("The desktop Tailscale connection is unavailable")?;
        let out = super::output(
            Command::new(path).env("TAILSCALE_BE_CLI", "1").arg("down"),
            12,
        )
        .await?;
        if !out.status.success() {
            let _ =
                super::output(Command::new(path).env("TAILSCALE_BE_CLI", "1").arg("up"), 8).await;
            return Err("The desktop Tailscale connection could not be stopped".into());
        }
    }
    let result = async {
        // No flags: Tailscale treats a bare up as resuming the same profile.
        // Killing this waiting CLI after 8s does not cancel daemon-side login.
        let attempt = super::output(super::tailscale_command(cli).arg("up"), 8).await;
        if let Ok(out) = attempt {
            if !out.status.success() && String::from_utf8_lossy(&out.stderr).to_lowercase().contains("access denied") {
                return Err("This account cannot manage the Tailscale system daemon. Repair its setup from the account that installed it.".into());
            }
        }
        let until = tokio::time::Instant::now() + Duration::from_secs(300);
        let mut opened = String::new();
        loop {
            if let Some(status) = cli_status(cli).await {
                let (state, address, _) = super::parse_tailscale_status(&status);
                if state == "Running" && address.is_some() { return Ok(address); }
                open_auth(&status, &mut opened).await?;
            }
            if tokio::time::Instant::now() >= until { return Err("Tailscale sign-in did not finish. Try connecting again.".into()); }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }.await;
    if result.is_err() {
        let _ = super::output(super::tailscale_command(cli).arg("down"), 8).await;
        if gui_running {
            if let Some(path) = gui {
                let _ = super::output(Command::new(path).env("TAILSCALE_BE_CLI", "1").arg("up"), 8)
                    .await;
            }
        }
    }
    result
}

#[cfg(target_os = "macos")]
pub(crate) async fn ensure(resources: &Path) -> Result<SetupOutcome, String> {
    let root = runtime_root(resources)?;
    let expected = option_env!("H_STUDIO_TAILSCALE_MANIFEST_SHA256")
        .filter(|value| valid_hash(value))
        .ok_or("This app build does not include a verified Tailscale system runtime")?;
    let verified =
        tokio::task::spawn_blocking(move || verify_runtime_with_digest(&root, Some(expected)))
            .await
            .map_err(|e| e.to_string())??;
    let previous = gui_state().await;
    let mut previous_address = previous
        .as_ref()
        .and_then(|(_, value)| super::parse_tailscale_status(value).1);
    let restore_gui = previous
        .as_ref()
        .is_some_and(|(_, value)| value["BackendState"] == "Running");
    let gui = previous.as_ref().map(|(path, _)| path.clone());
    if let Some(cli) = managed_cli().await {
        let status = cli_status(&cli).await.unwrap_or(Value::Null);
        let (_, address, _) = super::parse_tailscale_status(&status);
        if !restore_gui && address.is_some() {
            previous_address = address.clone();
        }
        let installed = std::fs::read(
            cli.parent()
                .ok_or("Invalid Tailscale CLI path")?
                .join("runtime-manifest.json"),
        )
        .ok();
        if installed.as_deref() == Some(verified.manifest.as_slice()) {
            let old = previous_address.or_else(|| address.clone());
            let connected =
                if status["BackendState"] == "Running" && address.is_some() && !restore_gui {
                    address
                } else {
                    connect_existing(&cli, gui.as_deref(), restore_gui).await?
                };
            return Ok(SetupOutcome {
                connected: connected.is_some(),
                address_changed: old.is_some() && old != connected,
                previous_address: old,
                address: connected,
            });
        }
    }
    let (uid, user) = current_account().await?;
    let transaction = uuid::Uuid::new_v4().simple().to_string();
    let transaction_dir = PathBuf::from(ROOT).join(format!(".setup-{transaction}"));
    let ready = transaction_dir.join("ready");
    let mut cancellation = CancelSetup {
        path: transaction_dir.join("cancel"),
        complete: false,
    };
    let script = install_script(
        &verified,
        &transaction,
        &uid,
        &user,
        gui.as_deref(),
        restore_gui,
    )?;
    let mut install = tokio::spawn(async move { super::elevate(&script).await });
    let mut started_login = false;
    let mut opened_auth = String::new();
    let mut tick = tokio::time::interval(Duration::from_millis(1000));
    loop {
        tokio::select! {
            result = &mut install => {
                result.map_err(|e| e.to_string())??;
                let status = cli_status(Path::new(CLI)).await.ok_or("Tailscale setup finished but its status is unavailable")?;
                let (state, address, _) = super::parse_tailscale_status(&status);
                if state != "Running" || address.is_none() { return Err("Tailscale setup did not confirm a connected system daemon".into()); }
                cancellation.complete = true;
                return Ok(SetupOutcome {connected:true,address_changed:previous_address.is_some() && previous_address != address,previous_address,address});
            }
            _ = tick.tick() => {
                if !ready.is_file() { continue; }
                if !started_login {
                    started_login = true;
                    // Bare up preserves all previously configured preferences.
                    // A bounded client lifetime still lets the daemon continue login.
                    let _ = super::output(super::tailscale_command(Path::new(CLI)).arg("up"), 8).await;
                }
                if let Some(status) = cli_status(Path::new(CLI)).await {
                    open_auth(&status, &mut opened_auth).await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("h-studio-tail-runtime-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        let mut executable = vec![0; 32];
        executable[..8].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]);
        let mut files = BTreeMap::new();
        for name in ["tailscale", "tailscaled", "LICENSE"] {
            let bytes: &[u8] = if name == "LICENSE" {
                b"BSD-3-Clause"
            } else {
                &executable
            };
            std::fs::write(path.join(name), bytes).unwrap();
            files.insert(name, sha(bytes));
        }
        std::fs::write(path.join("runtime-manifest.json"), serde_json::to_vec(&serde_json::json!({"schema":1,"platform":"darwin","arch":"arm64","version":"1.104.4","commit":"a".repeat(40),"files":files})).unwrap()).unwrap();
        path
    }
    #[test]
    fn bundled_runtime_checks_hashes_and_native_architecture() {
        let root = fixture();
        assert!(verify_runtime(&root).is_ok());
        let digest = sha(&std::fs::read(root.join("runtime-manifest.json")).unwrap());
        assert!(verify_runtime_with_digest(&root, Some(&digest)).is_ok());
        assert!(verify_runtime_with_digest(&root, Some(&"0".repeat(64))).is_err());
        std::fs::write(root.join("tailscale"), b"changed").unwrap();
        assert!(verify_runtime(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn bundled_runtime_refuses_symlinks_and_parent_paths() {
        let root = fixture();
        std::fs::remove_file(root.join("LICENSE")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("LICENSE")).unwrap();
        assert!(verify_runtime(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
        let root = fixture();
        let path = root.join("runtime-manifest.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["files"]["../outside"] = Value::String("a".repeat(64));
        std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(verify_runtime(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    // This transaction embeds and validates POSIX macOS GUI paths.
    #[cfg(unix)]
    #[test]
    fn install_transaction_is_scoped_verified_and_rollback_capable() {
        let root = fixture();
        let runtime = verify_runtime(&root).unwrap();
        let script = install_script(
            &runtime,
            &"a".repeat(32),
            "501",
            "name' $(not-a-command)",
            Some(Path::new(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            )),
            true,
        )
        .unwrap();
        assert!(script.find("/usr/bin/shasum").unwrap() < script.find("run_gui down").unwrap());
        assert!(script.contains("trap cleanup EXIT"));
        assert!(script.contains("run_gui up >/dev/null"));
        assert!(script.contains("login_deadline="));
        assert!(script.contains("bounded_cli status --json"));
        assert!(script.contains("bounded_command \"$CLI\" --socket=/var/run/tailscaled.socket \"$@\""));
        assert!(script.contains(&format!("set --operator={}", quote("name' $(not-a-command)"))));
        assert!(!script.contains("logout"));
        assert!(!script.contains("security delete"));
        assert!(!script.contains("sudoers"));
        assert!(!script.contains("chmod 777"));
        #[cfg(unix)]
        {
            let mut child = std::process::Command::new("/bin/sh")
                .arg("-n")
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
            assert!(child.wait().unwrap().success());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn daemon_plist_uses_persistent_root_state_and_no_user_login_session() {
        let text = plist();
        assert!(text.contains("<key>RunAtLoad</key><true/>"));
        assert!(text.contains("<key>KeepAlive</key><true/>"));
        assert!(text.contains(
            "--state=/Library/Application Support/hStudio/Tailscale/state/tailscaled.state"
        ));
        assert!(!text.contains("UserName"));
        assert!(!text.contains("gui/"));
    }
    #[cfg(unix)]
    fn executable(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(unix)]
    fn sandbox_transaction(scenario: &str) {
        let base = std::env::temp_dir().join(format!(
            "h-studio-tail-transaction-{}",
            uuid::Uuid::new_v4()
        ));
        let source = base.join("source");
        let mock = base.join("mock");
        let library = base.join("Library");
        let managed = library.join("Application Support/hStudio/Tailscale");
        let launchd = library.join("LaunchDaemons");
        for path in [
            &source,
            &mock,
            &managed.join("bin"),
            &managed.join("state"),
            &launchd,
        ] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::write(managed.join("bin/old-marker"), b"previous-runtime").unwrap();
        std::fs::write(
            managed.join("state/tailscaled.state"),
            b"previous-private-keys",
        )
        .unwrap();
        std::fs::write(
            launchd.join("com.hstudio.tailscaled.plist"),
            b"previous-plist",
        )
        .unwrap();
        std::fs::write(base.join("registered"), b"1").unwrap();
        std::fs::write(base.join("gui-keychain"), b"desktop-node-keys").unwrap();
        let gui = base.join("gui");
        executable(
            &gui,
            "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$SANDBOX/gui-actions\"\n",
        );
        let cli = r##"#!/bin/sh
case "$1" in --socket=*) shift;; esac
case "$1" in
 set) if [ "$SCENARIO" = stalled ]; then exec /bin/sleep 30; fi; printf 'operator\n' >> "$SANDBOX/actions";;
 status)
  if [ "$SCENARIO" = success ]; then echo '{"BackendState":"Running"}'
  else printf 'new-state-during-login' > "$SANDBOX/Library/Application Support/hStudio/Tailscale/state/tailscaled.state"; echo '{"BackendState":"NeedsLogin"}'; fi;;
esac
"##;
        executable(&source.join("tailscale"), cli);
        executable(&source.join("tailscaled"), "#!/bin/sh\nexit 0\n");
        std::fs::write(source.join("LICENSE"), b"BSD-3-Clause").unwrap();
        let files = ["tailscale", "tailscaled", "LICENSE"]
            .into_iter()
            .map(|name| {
                (
                    name.to_string(),
                    sha(&std::fs::read(source.join(name)).unwrap()),
                )
            })
            .collect();
        let runtime = VerifiedRuntime {
            directory: source.clone(),
            manifest: b"verified manifest".to_vec(),
            files,
        };
        let mut script = install_script(
            &runtime,
            &"a".repeat(32),
            "501",
            "desktop",
            Some(Path::new(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            )),
            true,
        )
        .unwrap();
        if scenario == "tampered" {
            std::fs::write(source.join("tailscale"), b"unverified replacement").unwrap();
        }
        executable(
            &mock.join("launchctl"),
            r##"#!/bin/sh
case "$1" in
 print) [ "$2" = system/com.hstudio.tailscaled ] && [ -f "$SANDBOX/registered" ];;
 bootout) echo bootout >> "$SANDBOX/actions"; /bin/rm -f "$SANDBOX/registered";;
 bootstrap) echo bootstrap >> "$SANDBOX/actions"; /usr/bin/touch "$SANDBOX/registered";;
 asuser) shift 2; exec "$@";;
 enable) :;;
esac
"##,
        );
        executable(&mock.join("sudo"), "#!/bin/sh\nshift 2\nexec \"$@\"\n");
        executable(
            &mock.join("stat"),
            "#!/bin/sh\ncase \"$2\" in %u) echo 0;; %Lp) echo 755;; esac\n",
        );
        executable(&mock.join("ps"), "#!/bin/sh\necho 501\n");
        executable(
            &mock.join("sleep"),
            "#!/bin/sh\nif [ \"$1\" = 8 ] || [ \"$1\" = 10 ]; then exec /bin/sleep 1; fi\nexit 0\n",
        );
        executable(&mock.join("date"), "#!/bin/sh\nn=0; [ ! -f \"$SANDBOX/clock\" ] || n=$(/bin/cat \"$SANDBOX/clock\"); if [ \"$SCENARIO\" = stalled ]; then n=$((n+20)); else n=$((n+1)); fi; echo \"$n\" > \"$SANDBOX/clock\"; echo \"$n\"\n");
        executable(&mock.join("jot"), "#!/bin/sh\nprintf '1\\n2\\n'\n");
        executable(&mock.join("chown"), "#!/bin/sh\nexit 0\n");
        executable(
            &mock.join("plutil"),
            r##"#!/bin/sh
case "$1" in -lint) exit 0;; -extract) text=$(/bin/cat); case "$text" in *Running*) echo Running;; *) echo NeedsLogin;; esac;; esac
"##,
        );
        executable(
            &mock.join("install"),
            r##"#!/bin/sh
set -eu
directory=0
mode=644
while [ $# -gt 0 ]; do
 case "$1" in -d) directory=1; shift;; -o|-g) shift 2;; -m) mode=$2; shift 2;; *) break;; esac
done
if [ "$directory" = 1 ]; then for path in "$@"; do /bin/mkdir -p "$path"; /bin/chmod "$mode" "$path"; done
else /bin/cp "$1" "$2"; /bin/chmod "$mode" "$2"; fi
"##,
        );
        // Keep real temporary filesystem operations and SHA verification, but
        // replace every OS service/ownership operation with sandbox executables.
        script = script
            .replace("/Library/", &format!("{}/", library.display()))
            .replace(
                "/var/run/tailscaled.socket",
                &base.join("absent-socket").to_string_lossy(),
            )
            .replace(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                &gui.to_string_lossy(),
            );
        for (system, name) in [
            ("/bin/launchctl", "launchctl"),
            ("/usr/bin/sudo", "sudo"),
            ("/usr/bin/stat", "stat"),
            ("/bin/ps", "ps"),
            ("/bin/sleep", "sleep"),
            ("/bin/date", "date"),
            ("/usr/bin/jot", "jot"),
            ("/usr/sbin/chown", "chown"),
            ("/usr/bin/plutil", "plutil"),
            ("/usr/bin/install", "install"),
        ] {
            script = script.replace(system, &mock.join(name).to_string_lossy());
        }
        let file = base.join("transaction.sh");
        std::fs::write(&file, script).unwrap();
        let out = std::process::Command::new("/bin/sh")
            .arg(&file)
            .env("SANDBOX", &base)
            .env("SCENARIO", scenario)
            .output()
            .unwrap();
        let actions = std::fs::read_to_string(base.join("gui-actions")).unwrap_or_default();
        if scenario == "success" {
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(actions, "down\n");
            assert!(!managed.join("bin/old-marker").exists());
            assert!(managed.join("bin/tailscale").is_file());
            assert_eq!(
                std::fs::read(managed.join("state/tailscaled.state")).unwrap(),
                b"previous-private-keys"
            );
        } else {
            assert!(!out.status.success());
            assert_eq!(
                std::fs::read(managed.join("bin/old-marker")).unwrap(),
                b"previous-runtime"
            );
            assert_eq!(
                std::fs::read(managed.join("state/tailscaled.state")).unwrap(),
                b"previous-private-keys"
            );
            assert_eq!(
                std::fs::read(launchd.join("com.hstudio.tailscaled.plist")).unwrap(),
                b"previous-plist"
            );
            assert_eq!(
                actions,
                if scenario == "tampered" {
                    ""
                } else {
                    "down\nup\n"
                }
            );
        }
        assert_eq!(
            std::fs::read(base.join("gui-keychain")).unwrap(),
            b"desktop-node-keys"
        );
        assert!(base.join("registered").is_file());
        assert!(!managed.join(format!(".setup-{}", "a".repeat(32))).exists());
        std::fs::remove_dir_all(base).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn system_setup_transaction_commits_without_deleting_the_gui_profile() {
        sandbox_transaction("success");
    }
    #[cfg(unix)]
    #[test]
    fn system_setup_auth_failure_restores_old_runtime_state_and_gui_connection() {
        sandbox_transaction("auth-failed");
    }
    #[cfg(unix)]
    #[test]
    fn system_setup_copy_tampering_is_rejected_before_the_gui_is_disconnected() {
        sandbox_transaction("tampered");
    }
    #[cfg(unix)]
    #[test]
    fn stalled_daemon_control_is_bounded_and_rolls_back() {
        let started = std::time::Instant::now();
        sandbox_transaction("stalled");
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }
    #[test]
    fn cancelled_setup_writes_only_its_scoped_marker() {
        let root =
            std::env::temp_dir().join(format!("h-studio-tail-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let marker = root.join("cancel");
        std::fs::write(&marker, b"0").unwrap();
        drop(CancelSetup {
            path: marker.clone(),
            complete: false,
        });
        assert_eq!(std::fs::read(&marker).unwrap(), b"1");
        std::fs::write(&marker, b"0").unwrap();
        drop(CancelSetup {
            path: marker.clone(),
            complete: true,
        });
        assert_eq!(std::fs::read(&marker).unwrap(), b"0");
        std::fs::remove_dir_all(root).unwrap();
    }
}
