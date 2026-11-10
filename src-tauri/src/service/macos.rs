//! launchd owns the same headless runner used by the desktop controls.
//!
//! Installation authorizes a single, fixed LaunchDaemon running as the user,
//! never root. Its private activation socket is the only manual-start trigger.
//! RunAtLoad performs a short boot check; without the user's boot marker or an
//! authenticated activation connection it exits before initializing the engine.
//! Consequently Start, Stop and changing the boot preference need no elevation.
use super::*;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;

#[path = "macos_bundle.rs"]
mod bundle;

const INSTALLER: &str = include_str!("../../scripts/install-macos-service.sh");
const WARNING: &str = "Keep model folders accessible at their configured paths. Stop the provider before rebuilding source. FileVault still requires the disk to be unlocked at startup.";

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn label() -> String {
    format!("io.hstudio.runner.{}", uid())
}

fn job() -> String {
    format!("system/{}", label())
}

fn plist_path() -> PathBuf {
    PathBuf::from("/Library/LaunchDaemons").join(format!("{}.plist", label()))
}

fn activation_path() -> PathBuf {
    PathBuf::from(format!(
        "/private/var/db/h-studio-{}/activation.sock",
        uid()
    ))
}

fn marker(data_dir: &Path) -> PathBuf {
    data_dir.join("service/run-at-boot")
}

fn boot_check_path(data_dir: &Path) -> PathBuf {
    data_dir.join("service/launchd-boot-check")
}

fn staged_runtime_identity(data_dir: &Path) -> Result<Value, String> {
    let current = data_dir.join("service/managed-runtime");
    match fs::symlink_metadata(&current) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(error) => return Err(error.to_string()),
        Ok(metadata) if !metadata.file_type().is_symlink() || metadata.uid() != uid() => return Err("Invalid managed provider runtime".into()),
        _ => {}
    }
    let generation = fs::canonicalize(&current).map_err(|e| e.to_string())?;
    let generations = fs::canonicalize(data_dir.join("service/runtime-generations")).map_err(|e| e.to_string())?;
    if generation.parent() != Some(generations.as_path()) { return Err("Invalid provider runtime generation".into()); }
    let name = generation.file_name().and_then(|v|v.to_str()).filter(|v|uuid::Uuid::parse_str(v).is_ok()).ok_or("Invalid provider runtime generation")?;
    let stamp = read_source_stamp(&generation).ok_or("The provider runtime inventory is missing")?;
    let hash = stamp["executableSha256"].as_str().filter(|v| v.len()==64 && v.bytes().all(|b|b.is_ascii_hexdigit())).ok_or("Invalid provider executable inventory")?;
    Ok(json!({"generation":name,"executableSha256":hash}))
}
fn boot_check_completed(data_dir: &Path) -> bool {
    let path = boot_check_path(data_dir);
    let Ok(metadata) = fs::symlink_metadata(&path) else { return false; };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.uid()!=uid() || metadata.mode()&0o077!=0 || metadata.len()>4096 { return false; }
    let Ok(value) = fs::read(path).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).map_err(std::io::Error::other)) else { return false; };
    value["pid"].as_u64().is_some_and(|pid|pid>1) && staged_runtime_identity(data_dir).is_ok_and(|identity|value["runtime"]==identity)
}

fn record_boot_check(data_dir: &Path) -> Result<(), String> {
    let directory = private_directory(data_dir)?;
    let temporary = directory.join(format!(".launchd-boot-check-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        let record = json!({"pid":std::process::id(),"runtime":staged_runtime_identity(data_dir)?});
        file.write_all(record.to_string().as_bytes()).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&temporary, boot_check_path(data_dir)).map_err(|error| error.to_string())
    })();
    let _ = fs::remove_file(temporary);
    result
}

fn boot_enabled(data_dir: &Path) -> bool {
    let path = marker(data_dir);
    fs::symlink_metadata(&path).is_ok_and(|metadata| {
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == uid()
            && metadata.mode() & 0o077 == 0
            && metadata.len() == 2
            && fs::read(&path).is_ok_and(|value| value == b"1\n")
    })
}

fn private_directory(data_dir: &Path) -> Result<PathBuf, String> {
    let directory = data_dir.join("service");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let metadata = fs::symlink_metadata(&directory).map_err(|error| error.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || metadata.uid() != uid() {
        return Err(
            "The provider service data directory must be a folder owned by your account".into(),
        );
    }
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    Ok(directory)
}

fn set_boot_enabled(data_dir: &Path, enabled: bool) -> Result<(), String> {
    let directory = private_directory(data_dir)?;
    let path = marker(data_dir);
    if enabled {
        // Atomic replacement also ensures a crash never leaves a partial marker.
        let temporary = directory.join(format!(".run-at-boot-{}", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&temporary)
                .map_err(|error| error.to_string())?;
            file.write_all(b"1\n").map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            fs::rename(&temporary, &path).map_err(|error| error.to_string())
        })();
        let _ = fs::remove_file(temporary);
        result
    } else {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn installed_for(data_dir: &Path) -> bool {
    if [Path::new("/"), Path::new("/Library"), Path::new("/Library/LaunchDaemons")].into_iter().any(|path| {
        !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()
            && !metadata.file_type().is_symlink() && metadata.uid() == 0 && metadata.mode() & 0o022 == 0)
    }) { return false; }
    let path = plist_path();
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return false;
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.uid() != 0
        || metadata.mode() & 0o022 != 0
        || metadata.len() > 128 * 1024
    {
        return false;
    }
    let Ok(contents) = fs::read(path) else {
        return false;
    };
    let Some(username) = account_name(uid()) else { return false; };
    parse_plist(&contents).is_some_and(|configuration| installation_identity(&configuration, data_dir, uid(), &username))
}

fn account_name(account_uid: u32) -> Option<String> {
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let error = unsafe { libc::getpwuid_r(account_uid, &mut record, buffer.as_mut_ptr().cast(), buffer.len(), &mut result) };
        if error == libc::ERANGE && buffer.len() < 1024 * 1024 { buffer.resize(buffer.len() * 2, 0); continue; }
        if error != 0 || result.is_null() || record.pw_name.is_null() { return None; }
        return unsafe { std::ffi::CStr::from_ptr(record.pw_name) }.to_str().ok().map(str::to_owned);
    }
}

fn parse_plist(contents: &[u8]) -> Option<Value> {
    use std::process::{Command, Stdio};
    if contents.len() > 128 * 1024 { return None; }
    let mut child = Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    if child.stdin.take()?.write_all(contents).is_err() {
        let _ = child.kill(); let _ = child.wait(); return None;
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() || output.stdout.len() > 256 * 1024 { return None; }
    serde_json::from_slice(&output.stdout).ok()
}

/// Installation identity is the protected launchd configuration. Human-facing
/// comments are deliberately irrelevant to ownership and can change branding.
fn installation_identity(configuration: &Value, data_dir: &Path, account_uid: u32, username: &str) -> bool {
    let executable = data_dir.join("service/managed-runtime/h-studio").to_string_lossy().into_owned();
    let resources = data_dir.join("service/managed-runtime/resources").to_string_lossy().into_owned();
    let arguments = json!([
        executable, "--headless", "--launchd-managed",
        "--resources", resources, "--data-dir", data_dir.to_string_lossy(),
    ]);
    configuration["Label"] == format!("io.hstudio.runner.{account_uid}")
        && configuration["UserName"] == username
        && configuration.get("Program").is_none()
        && configuration.get("GroupName").is_none()
        && configuration.get("RootDirectory").is_none()
        && configuration["ProgramArguments"] == arguments
        && configuration["WorkingDirectory"] == data_dir.to_string_lossy().as_ref()
        && configuration.pointer("/Sockets/Activation/SockPathName").and_then(Value::as_str)
            == Some(format!("/private/var/db/h-studio-{account_uid}/activation.sock").as_str())
        && configuration.pointer("/Sockets/Activation/SockFamily").and_then(Value::as_str) == Some("Unix")
        && configuration.pointer("/Sockets/Activation/SockType").and_then(Value::as_str) == Some("stream")
        && configuration.pointer("/Sockets/Activation/SockPathOwner").and_then(Value::as_u64) == Some(u64::from(account_uid))
        && configuration.pointer("/Sockets/Activation/SockPathMode").and_then(Value::as_u64) == Some(0o600)
}

fn activation_ready() -> bool {
    let path = activation_path();
    let Some(parent) = path.parent() else {
        return false;
    };
    let secure_parent = fs::symlink_metadata(parent).is_ok_and(|metadata| {
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == 0
            && metadata.mode() & 0o022 == 0
    });
    secure_parent
        && fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && metadata.uid() == uid()
                && metadata.mode() & 0o777 == 0o600
        })
}

fn runtime_ready(data_dir: &Path) -> bool {
    let current = data_dir.join("service/managed-runtime");
    let Ok(link) = fs::symlink_metadata(&current) else {
        return false;
    };
    if !link.file_type().is_symlink() || link.uid() != uid() {
        return false;
    }
    let Ok(target) = fs::canonicalize(current) else {
        return false;
    };
    let Ok(generations) = fs::canonicalize(data_dir.join("service/runtime-generations")) else {
        return false;
    };
    target.parent() == Some(generations.as_path())
        && target.join("h-studio").is_file()
        && target.join("resources/runtimes/llama-server").is_file()
        && target
            .join("resources/runtimes/runtime-manifest.json")
            .is_file()
}

async fn launchd_description() -> Option<String> {
    let mut command = tokio::process::Command::new("/bin/launchctl");
    command.args(["print", &job()]).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn job_pid(description: &str) -> Option<i32> {
    description.lines().find_map(|line| {
        line.trim()
            .strip_prefix("pid = ")
            .and_then(|value| value.trim().parse::<i32>().ok())
            .filter(|pid| *pid > 1)
    })
}

fn launchd_log_issue() -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    for name in ["launchd.log", "launchd-error.log"] {
        let path=PathBuf::from(format!("/private/var/log/h-studio-{}/{name}",uid()));
        let writable=fs::symlink_metadata(&path).is_ok_and(|metadata|metadata.is_file()&&!metadata.file_type().is_symlink()&&metadata.nlink()==1)
            && std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path|unsafe{libc::access(path.as_ptr(),libc::W_OK)}==0);
        if !writable {return Some(format!("The provider cannot write its macOS service log at {}. Repair provider setup in Settings before starting it.",path.display()));}
    }
    None
}
fn launchd_exit_code(description: &str) -> Option<i32> {
    description.lines().find_map(|line|line.trim().strip_prefix("last exit code = ").and_then(|code|code.trim().parse().ok()))
}

// Explicit Start may replace a missing or outdated private runtime. Its
// authorization comes from the protected launchd registration and activation
// socket, independently of a successful boot check for an older generation.
fn start_registration_issue(installed: bool, socket: bool, loaded: bool, log_issue: Option<&str>) -> Option<String> {
    if !installed {
        Some("Complete provider service setup in the app before using the provider".into())
    } else if !socket {
        Some("The provider's private activation socket is missing or has invalid permissions. Repair provider setup in Settings before starting it.".into())
    } else if !loaded {
        Some("macOS has not loaded the provider's launchd registration. Repair provider setup in Settings before starting it.".into())
    } else {
        log_issue.map(str::to_owned)
    }
}

pub(super) async fn system_status(data_dir: &Path) -> SystemServiceStatus {
    let data = data_dir.to_path_buf();
    let (installed, socket, runtime, enabled, daemon, checked, log_issue) = tokio::task::spawn_blocking(move || {
        (
            installed_for(&data),
            activation_ready(),
            runtime_ready(&data),
            boot_enabled(&data),
            daemon_available(&data),
            boot_check_completed(&data),
            launchd_log_issue(),
        )
    })
    .await
    .unwrap_or((false, false, false, false, false, false, None));
    let description = if installed {
        launchd_description().await
    } else {
        None
    };
    let loaded = description.is_some();
    let authenticated = daemon && matches!(tokio::time::timeout(Duration::from_secs(1), forward::<Value>(data_dir, "ping", json!({}))).await, Ok(Some(Ok(_))));
    let failed_exit = if !authenticated && description.as_deref().and_then(job_pid).is_none() { description.as_deref().and_then(launchd_exit_code).filter(|code|*code!=0) } else {None};
    let healthy = authenticated || (checked && failed_exit.is_none());
    let launch_failure = if installed { failed_exit.map(|code|format!("macOS could not start the provider service (launchd exit code {code}). Repair provider setup in Settings; the provider has not opened its control channel.")) } else {None};
    let warning = if installed { log_issue.clone().or(launch_failure) } else { None };
    SystemServiceStatus {
        supported: uid() != 0
            && Path::new("/bin/launchctl").is_file()
            && Path::new("/usr/bin/osascript").is_file(),
        setup_required: true,
        installed,
        control_ready: installed && socket && runtime && loaded && healthy && (authenticated || log_issue.is_none()),
        enabled: installed && enabled,
        active: daemon || description.as_deref().and_then(job_pid).is_some(),
        mode: "service".into(),
        reason: Some(if let Some(issue)=warning.as_ref() {
            issue.clone()
        } else if installed && !loaded {
            "macOS has not loaded the provider's launchd registration. Check provider setup in Settings.".into()
        } else if installed && !socket {
            "The provider's private activation socket is missing or has invalid permissions. Check provider setup in Settings.".into()
        } else if installed && !runtime {
            "The provider's private runtime files are missing or incomplete. Check provider setup in Settings.".into()
        } else if installed && !healthy {
            "macOS has not confirmed that this provider runtime can start. Repair provider setup in Settings.".into()
        } else { WARNING.into() }),
        warning,
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_literal(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn persistent_paths(state: &CoreState) -> Result<(PathBuf, PathBuf), String> {
    let executable = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| error.to_string())?;
    let resources = fs::canonicalize(&state.resources)
        .map_err(|error| format!("Cannot resolve runtime resources: {error}"))?;
    for path in [&executable, &resources, &state.data_dir] {
        let value = path.to_string_lossy();
        if !path.is_absolute()
            || value.contains(['\n', '\r'])
            || [
                "/private/tmp/",
                "/tmp/",
                "/private/var/folders/",
                "/Volumes/",
            ]
            .iter()
            .any(|prefix| value.starts_with(prefix))
        {
            return Err("Install hStudio in Applications or build from a persistent source folder before setting up its provider service. Temporary folders and mounted disk images cannot host the service.".into());
        }
    }
    let mut bundled = state.settings_snapshot()?;
    bundled.runner_path.clear();
    let runtime = crate::runner::resolve_binary(&bundled, &resources)?;
    let chat = crate::chat_remote::assets_root(&resources)?;
    stage_runtime(&state.data_dir, &executable, &runtime, &chat)
}

fn runtime_file_hash(path: &Path, limit: u64) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit {
        return Err("Invalid managed service file".into());
    }
    let mut input = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 { break; }
        total = total.checked_add(count as u64).ok_or("Managed service file is too large")?;
        if total > limit { return Err("Managed service file is too large".into()); }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn verified_staged_file(path: &Path, expected: &str, limit: u64) -> bool {
    runtime_file_hash(path, limit).is_ok_and(|hash| hash == expected)
}

fn source_stamp(executable: &Path, manifest: &[u8]) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::metadata(executable).map_err(|error| error.to_string())?;
    let modified = metadata
        .modified()
        .map_err(|error| error.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos()
        .to_string();
    Ok(json!({
        "executable": executable,
        "length": metadata.len(),
        "modified": modified,
        "executableSha256": runtime_file_hash(executable, 4 * 1024 * 1024 * 1024)?,
        "manifestSha256": format!("{:x}", Sha256::digest(manifest)),
    }))
}

fn copy_runtime_file(
    source: &Path,
    target: &Path,
    expected: Option<&str>,
    executable: bool,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::metadata(source)
        .map_err(|error| format!("Cannot read bundled runtime {}: {error}", source.display()))?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 * 1024 {
        return Err(format!(
            "Invalid bundled runtime file: {}",
            source.display()
        ));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut input = fs::File::open(source).map_err(|error| error.to_string())?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o700 } else { 0o600 })
        .open(target)
        .map_err(|error| error.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        output
            .write_all(&buffer[..count])
            .map_err(|error| error.to_string())?;
        hash.update(&buffer[..count]);
    }
    output.sync_all().map_err(|error| error.to_string())?;
    if expected.is_some_and(|expected| format!("{:x}", hash.finalize()) != expected) {
        return Err(format!("The bundled runtime changed or failed verification: {}. Prepare the runtime again before setting up its service.", source.display()));
    }
    Ok(())
}

fn chat_asset_manifest(root: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    use sha2::{Digest, Sha256};
    if fs::symlink_metadata(root).map_err(|error| error.to_string())?.file_type().is_symlink() {
        return Err("The remote chat bundle must be a regular directory".into());
    }
    let root = fs::canonicalize(root).map_err(|error| error.to_string())?;
    let mut files = std::collections::BTreeMap::new();
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(&root).follow_links(false).max_depth(8) {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_type().is_dir() { continue; }
        let path = entry.path();
        if !entry.file_type().is_file() || files.len() >= 2048 || path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gguf")) {
            return Err("The remote chat bundle contains an unsupported file".into());
        }
        let metadata = entry.metadata().map_err(|error| error.to_string())?;
        total = total.checked_add(metadata.len()).ok_or("The remote chat bundle is too large")?;
        if metadata.len() > 16 * 1024 * 1024 || total > 64 * 1024 * 1024 {
            return Err("The remote chat bundle is too large".into());
        }
        let relative = path.strip_prefix(&root).map_err(|error| error.to_string())?;
        let name = relative.to_str().ok_or("Invalid remote chat asset name")?.to_owned();
        files.insert(name, format!("{:x}", Sha256::digest(fs::read(path).map_err(|error| error.to_string())?)));
    }
    if !files.contains_key("index.html") { return Err("The remote chat bundle is missing its index".into()); }
    Ok(files)
}

/// launchd jobs cannot inherit the GUI's Desktop/Documents privacy grant.
/// A private, versioned copy keeps both source builds and packaged apps usable
/// without granting a background process access to those personal folders.
/// Only declared runtime files and the bounded chat frontend bundle are copied;
/// models and arbitrary source/resource trees are never traversed.
fn stage_runtime(
    data_dir: &Path,
    executable: &Path,
    runtime: &Path,
    chat: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let service = private_directory(data_dir)?;
    let runtime_root = fs::canonicalize(
        runtime
            .parent()
            .ok_or("Bundled runtime has no parent folder")?,
    )
    .map_err(|error| error.to_string())?;
    let manifest_path = runtime_root.join("runtime-manifest.json");
    let metadata = fs::metadata(&manifest_path)
        .map_err(|error| format!("Bundled runtime manifest is missing: {error}"))?;
    if !metadata.is_file() || metadata.len() > 256 * 1024 {
        return Err("Bundled runtime manifest is invalid".into());
    }
    let bytes = fs::read(&manifest_path).map_err(|error| error.to_string())?;
    let manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Invalid bundled runtime manifest: {error}"))?;
    let files = manifest
        .get("files")
        .and_then(Value::as_object)
        .filter(|files| !files.is_empty() && files.len() <= 1024)
        .ok_or("Bundled runtime manifest does not list its files")?;
    if manifest.get("platform").and_then(Value::as_str) != Some("darwin")
        || !files.contains_key("llama-server")
    {
        return Err("The bundled service runtime must be a verified macOS llama.cpp build".into());
    }
    let chat_files = chat_asset_manifest(chat)?;
    let application = bundle::inspect(executable)?;
    let resources = runtime_root.parent().ok_or("Bundled resources are unavailable")?;
    let image_files = if application.is_none() { crate::image_generation::service_assets(resources)? } else { Default::default() };
    let mut stamp = source_stamp(executable, &bytes)?;
    stamp["chatFiles"] = serde_json::to_value(&chat_files).map_err(|error| error.to_string())?;
    if !image_files.is_empty() { stamp["imageFiles"] = json!(&image_files); }
    if let Some(application) = &application { stamp["appBundle"] = application.stamp(); }
    let current = service.join("managed-runtime");
    let generations = service.join("runtime-generations");
    fs::create_dir_all(&generations).map_err(|error| error.to_string())?;
    let generation_metadata =
        fs::symlink_metadata(&generations).map_err(|error| error.to_string())?;
    if !generation_metadata.is_dir()
        || generation_metadata.file_type().is_symlink()
        || generation_metadata.uid() != uid()
    {
        return Err("The managed runtime folder must belong to your account".into());
    }
    fs::set_permissions(&generations, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let generations = fs::canonicalize(generations).map_err(|error| error.to_string())?;
    if let Ok(existing) = fs::symlink_metadata(&current) {
        if !existing.file_type().is_symlink() || existing.uid() != uid() {
            return Err(
                "The managed runtime path is occupied by an unexpected file or folder".into(),
            );
        }
        if let Ok(target) = fs::canonicalize(&current) {
            let valid_generation = target.parent() == Some(generations.as_path());
            let existing_stamp = read_source_stamp(&target);
            if valid_generation
                && existing_stamp.as_ref() == Some(&stamp)
                && if application.is_some() { bundle::matches(&target, &stamp) } else { stamp["executableSha256"].as_str().is_some_and(|hash| verified_staged_file(&target.join("h-studio"), hash, 4 * 1024 * 1024 * 1024)) }
                && fs::read(target.join("resources/runtimes/runtime-manifest.json")).is_ok_and(|manifest| manifest == bytes)
                && files.iter().all(|(name, hash)| hash.as_str().is_some_and(|hash| verified_staged_file(&target.join("resources/runtimes").join(name), hash, 4 * 1024 * 1024 * 1024)))
                && chat_files.iter().all(|(name, hash)| verified_staged_file(&target.join("resources/chat").join(name), hash, 16 * 1024 * 1024))
                && image_files.iter().all(|(name, hash)| verified_staged_file(&target.join("resources").join(name), hash, 128 * 1024 * 1024))
            {
                return Ok((current.join("h-studio"), current.join("resources")));
            }
        }
    }
    let generation = generations.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&generation).map_err(|error| error.to_string())?;
    fs::set_permissions(&generation, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let link = service.join(format!(".managed-runtime-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        if let Some(application) = &application {
            // Preserve the complete signed app envelope. A bare copy loses its
            // Info.plist/CodeResources association even when Mach-O bytes match.
            for (name, expected) in files {
                let relative = Path::new(name);
                if relative.as_os_str().is_empty() || !relative.components().all(|part| matches!(part, std::path::Component::Normal(_))) {
                    return Err("Invalid bundled runtime path".into());
                }
                let source = fs::canonicalize(runtime_root.join(relative)).map_err(|error|error.to_string())?;
                if !source.starts_with(&runtime_root) || !expected.as_str().is_some_and(|hash|verified_staged_file(&source,hash,4*1024*1024*1024)) {
                    return Err("The bundled runtime failed verification".into());
                }
            }
            application.copy(&generation)?;
        } else {
        copy_runtime_file(executable, &generation.join("h-studio"), None, true)?;
        let destination = generation.join("resources/runtimes");
        for (name, hash) in files {
            let relative = Path::new(name);
            let expected = hash
                .as_str()
                .filter(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or("A bundled runtime file has no valid verification hash")?;
            if relative.as_os_str().is_empty()
                || !relative
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_)))
                || relative
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
            {
                return Err("The bundled runtime manifest contains an invalid file path".into());
            }
            let source =
                fs::canonicalize(runtime_root.join(relative)).map_err(|error| error.to_string())?;
            if !source.starts_with(&runtime_root) {
                return Err("A bundled runtime file points outside its runtime folder".into());
            }
            let executable = fs::metadata(&source)
                .map_err(|error| error.to_string())?
                .mode()
                & 0o111
                != 0;
            copy_runtime_file(
                &source,
                &destination.join(relative),
                Some(expected),
                executable,
            )?;
        }
        fs::write(destination.join("runtime-manifest.json"), &bytes)
            .map_err(|error| error.to_string())?;
        for (name, hash) in &chat_files {
            copy_runtime_file(&chat.join(name), &generation.join("resources/chat").join(name), Some(hash), false)?;
        }
        for (name, hash) in &image_files {
            copy_runtime_file(&resources.join(name), &generation.join("resources").join(name), Some(hash), name.ends_with("/sd-cli"))?;
        }
        }
        let mut after = source_stamp(executable, &bytes)?;
        after["chatFiles"] = serde_json::to_value(chat_asset_manifest(chat)?).map_err(|error| error.to_string())?;
        if let Some(application) = bundle::inspect(executable)? { after["appBundle"] = application.stamp(); }
        else {
            let latest = crate::image_generation::service_assets(resources)?;
            if !latest.is_empty() { after["imageFiles"] = json!(latest); }
        }
        if after != stamp {
            return Err("The source build changed during provider setup. Finish building before retrying setup.".into());
        }
        let recorded = serde_json::to_vec(&stamp).map_err(|error| error.to_string())?;
        if recorded.len() > 8 * 1024 * 1024 { return Err("The staged application inventory is too large".into()); }
        fs::write(
            generation.join("source-stamp.json"),
            recorded,
        )
        .map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&generation, &link).map_err(|error| error.to_string())?;
        fs::rename(&link, &current).map_err(|error| error.to_string())?;
        prune_generations(&generations, &generation);
        Ok((current.join("h-studio"), current.join("resources")))
    })();
    if result.is_err() {
        let _ = fs::remove_file(link);
        let _ = fs::remove_dir_all(generation);
    }
    result
}

fn read_source_stamp(root: &Path) -> Option<Value> {
    let path = root.join("source-stamp.json");
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.uid() != uid() || metadata.len() > 8 * 1024 * 1024 { return None; }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn generation_contains_only_managed_files(root: &Path) -> bool {
    if let Some(stamp) = read_source_stamp(root).filter(|stamp| stamp.get("appBundle").is_some()) { return bundle::managed(root, &stamp); }
    let read_record = |relative: &str, limit: u64| -> Option<Value> {
        let path = root.join(relative);
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.uid() != uid() || metadata.len() > limit { return None; }
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    };
    let Some(manifest) = read_record("resources/runtimes/runtime-manifest.json", 256 * 1024) else { return false; };
    if manifest["platform"] != "darwin" { return false; }
    let Some(files) = manifest["files"].as_object().filter(|files| !files.is_empty() && files.len() <= 1024) else { return false; };
    let Some(stamp) = read_record("source-stamp.json", 1024 * 1024) else { return false; };
    let mut allowed = std::collections::HashSet::from([
        PathBuf::from("h-studio"), PathBuf::from("source-stamp.json"),
        PathBuf::from("resources/runtimes/runtime-manifest.json"),
    ]);
    for (base, names) in [("resources/runtimes", Some(files)), ("resources/chat", stamp["chatFiles"].as_object()), ("resources", stamp["imageFiles"].as_object())] {
        if let Some(names) = names {
            if names.len() > 2048 { return false; }
            for name in names.keys() {
                let relative = Path::new(name);
                if relative.as_os_str().is_empty() || !relative.components().all(|part| matches!(part, std::path::Component::Normal(_))) { return false; }
                allowed.insert(Path::new(base).join(relative));
            }
        }
    }
    for entry in walkdir::WalkDir::new(root).follow_links(false) {
        let Ok(entry) = entry else { return false; };
        if entry.path() == root { continue; }
        let Ok(relative) = entry.path().strip_prefix(root) else { return false; };
        if entry.file_type().is_dir() {
            if !allowed.iter().any(|file| file.starts_with(relative)) { return false; }
        } else if !entry.file_type().is_file() || !allowed.contains(relative)
            || relative.extension().is_some_and(|extension| ["gguf", "safetensors", "pt", "pth", "onnx", "pkl"].iter().any(|model| extension.eq_ignore_ascii_case(model))) {
            return false;
        }
    }
    true
}

fn prune_generations(root: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut previous = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path == current
                || uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
            {
                return None;
            }
            let metadata = fs::symlink_metadata(&path).ok()?;
            (metadata.is_dir() && !metadata.file_type().is_symlink() && metadata.uid() == uid())
                .then(|| (metadata.modified().unwrap_or(std::time::UNIX_EPOCH), path))
        })
        .collect::<Vec<_>>();
    previous.sort_by(|left, right| right.0.cmp(&left.0));
    // Retain the active generation and one previous generation for recovery.
    for (_, path) in previous.into_iter().skip(1) {
        // An app-generated directory can later contain user-owned data. Keep
        // that generation intact rather than pruning an unknown file or model.
        if generation_contains_only_managed_files(&path) {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn installer(state: &CoreState) -> Result<PathBuf, String> {
    let directory = private_directory(&state.data_dir)?;
    let path = directory.join("install-macos-service.sh");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o700)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|error| error.to_string())?;
    file.write_all(INSTALLER.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(path)
}

async fn administrative_action(state: &CoreState, operation: &str) -> Result<(), String> {
    let worker = state.clone();
    let preparing = operation == "prepare";
    let arguments = tokio::task::spawn_blocking(move || {
        let script = installer(&worker)?;
        let mut values = vec![
            "/bin/bash".to_owned(),
            script.to_string_lossy().into_owned(),
            if preparing {
                "prepare".into()
            } else {
                "remove".into()
            },
            uid().to_string(),
        ];
        if preparing {
            let (executable, resources) = persistent_paths(&worker)?;
            values.extend([
                executable.to_string_lossy().into_owned(),
                resources.to_string_lossy().into_owned(),
                worker.data_dir.to_string_lossy().into_owned(),
            ]);
        } else {
            values.push(worker.data_dir.to_string_lossy().into_owned());
        }
        Ok::<_, String>(values)
    })
    .await
    .map_err(|error| error.to_string())??;
    let shell = arguments
        .iter()
        .map(|value| shell_quote(value))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_literal(&shell)
    );
    let mut command = tokio::process::Command::new("/usr/bin/osascript");
    command.args(["-e", &script]).kill_on_drop(true);
    let output = match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(format!("Cannot open macOS service authorization: {error}")),
        Err(_) => {
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
            return Err("macOS service authorization timed out. Wait for it to finish, then check provider setup before another operation.".into());
        }
    };
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        if detail.contains("rollback is incomplete") || output.status.code().is_none() {
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
        }
        let message = if detail.trim().is_empty() {
            "macOS authorization was cancelled or denied"
        } else {
            detail.trim()
        };
        Err(format!(
            "Provider service {operation} was not completed: {message}"
        ))
    }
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
            let worker = state.clone();
            tokio::task::spawn_blocking(move || worker.persist_settings(configuration))
                .await
                .map_err(|error| error.to_string())??
        }
    };
    let worker = state.clone();
    tokio::task::spawn_blocking(move || worker.persist_settings(saved))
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
        persist(state, configuration).await?;
    }
    Ok(())
}

pub(super) async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
    let existing = system_status(&state.data_dir).await;
    if existing.installed
        && existing.control_ready
        && existing.warning.is_none()
        && !state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire)
    {
        reconcile(&state, existing.enabled).await?;
        return Ok(existing);
    }
    if !existing.supported {
        return Err("Provider service setup requires a normal macOS user account and launchd".into());
    }
    if existing.active {
        return Err(
            "Stop the provider from hStudio's tray menu before repairing its service installation"
                .into(),
        );
    }
    if existing.installed
        && !state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire)
        && activation_ready()
        && launchd_description().await.is_some()
    {
        // Missing private runtime files are the user's own data. Repair those
        // without rewriting an already valid root-owned launchd registration.
        let worker = state.clone();
        tokio::task::spawn_blocking(move || persistent_paths(&worker))
            .await
            .map_err(|error| error.to_string())??;
        let repaired = system_status(&state.data_dir).await;
        if repaired.control_ready && repaired.warning.is_none() {
            reconcile(&state, repaired.enabled).await?;
            return Ok(repaired);
        }
    }
    // Loading a repaired job must never start inference as an installation side
    // effect. Restore its boot preference after launchd's initial boot check.
    let before = boot_enabled(&state.data_dir);
    set_boot_enabled(&state.data_dir, false)?;
    match fs::remove_file(boot_check_path(&state.data_dir)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            let _ = set_boot_enabled(&state.data_dir, before);
            return Err(format!("Cannot reset the provider's boot check: {error}"));
        }
    }
    let result = administrative_action(&state, "prepare").await;
    if let Err(error) = result {
        let restored = set_boot_enabled(&state.data_dir, before);
        return Err(match restored {
            Ok(()) => error,
            Err(restore) => format!("{error}. Could not restore startup before login: {restore}"),
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let status = system_status(&state.data_dir).await;
        // The RunAtLoad boot check must finish before restoring a true marker.
        if status.installed
            && status.control_ready
            && !status.active
            && boot_check_completed(&state.data_dir)
        {
            set_boot_enabled(&state.data_dir, before)?;
            reconcile(&state, before).await?;
            state
                .gui_service_uncertain
                .store(false, std::sync::atomic::Ordering::Release);
            return Ok(system_status(&state.data_dir).await);
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = set_boot_enabled(&state.data_dir, before);
            return Err("The provider service was installed, but launchd has not confirmed its controls. Check setup again; inference was not started.".into());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

pub(super) async fn install(
    state: CoreState,
    enabled: bool,
) -> Result<SystemServiceStatus, String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err("Complete provider service setup before changing startup before login".into());
    }
    let mut configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
        Some(result) => result?,
        None => state.settings_snapshot()?,
    };
    let previous = configuration.clone();
    let before = boot_enabled(&state.data_dir);
    configuration.runner_before_login = enabled;
    if enabled {
        configuration.app_autostart = true;
        configuration.start_minimized = true;
        configuration.runner_autostart = true;
        configuration.close_to_tray = true;
    }
    persist(&state, configuration).await?;
    if let Err(error) = set_boot_enabled(&state.data_dir, enabled) {
        let restore = persist(&state, previous).await;
        let _ = set_boot_enabled(&state.data_dir, before);
        return Err(match restore {
            Ok(()) => error,
            Err(restore) => format!("{error}. Could not restore startup settings: {restore}"),
        });
    }
    Ok(system_status(&state.data_dir).await)
}

fn launchd_error_tail(since: std::time::SystemTime) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let path = PathBuf::from(format!("/private/var/log/h-studio-{}/launchd-error.log",uid()));
    let mut file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).ok()?;
    let metadata=file.metadata().ok()?;
    if !metadata.is_file() || metadata.nlink()!=1 || ![0,uid()].contains(&metadata.uid()) || metadata.modified().ok()? < since {return None;}
    let length=metadata.len().min(4096);
    file.seek(SeekFrom::End(-(length as i64))).ok()?;
    let mut bytes=Vec::new();file.take(length).read_to_end(&mut bytes).ok()?;
    let text=String::from_utf8_lossy(&bytes).chars().filter(|c|!c.is_control()||matches!(c,'\n'|'\t')).collect::<String>();
    let text=text.trim();(!text.is_empty()).then(||text.chars().take(2000).collect())
}
async fn start_failure(state: &CoreState, fallback: &str, since: std::time::SystemTime) -> String {
    let status=system_status(&state.data_dir).await;
    let mut message=status.warning.unwrap_or_else(||fallback.to_owned());
    if let Some(description)=launchd_description().await {
        if let Some(code)=launchd_exit_code(&description).filter(|code|*code!=0) {
            if !message.contains("exit code") {message.push_str(&format!(" launchd last exit code: {code}."));}
        }
    }
    if let Some(details)=launchd_error_tail(since) {message.push_str(&format!(" {details}"));}
    state.log("error",message.clone());
    message
}

async fn start_connected_provider(data_dir: &Path) -> Result<(), String> {
    forward::<()>(data_dir, "start_runner", json!({}))
        .await
        .ok_or("The provider control channel disappeared")?
}

pub(super) async fn runner_action(state: CoreState, start: bool) -> Result<(), String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed {
        let message=status.warning.or(status.reason).unwrap_or_else(|| "Complete provider service setup in the app before using the provider".into());
        state.log("error",message.clone());
        return Err(message);
    }
    if start {
        let (socket, log_issue) = tokio::task::spawn_blocking(|| (activation_ready(), launchd_log_issue()))
            .await.map_err(|error| error.to_string())?;
        let loaded = launchd_description().await.is_some();
        if let Some(message) = start_registration_issue(status.installed, socket, loaded, log_issue.as_deref()) {
            state.log("error", message.clone());
            return Err(message);
        }
        if daemon_available(&state.data_dir) {
            return start_connected_provider(&state.data_dir).await;
        }
        // Socket activation is authorized by filesystem ownership and launchd's
        // UserName. There is no admin dialog, shell or implicit setup here.
        // Wait for an exiting previous owner, then finish the bounded private
        // copy before starting the separate control-channel deadline.
        let already_running = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Ok(Some(Ok(_))) = tokio::time::timeout(Duration::from_secs(1), forward::<Value>(&state.data_dir, "ping", json!({}))).await {
                    return true;
                }
                if launchd_description().await.as_deref().and_then(job_pid).is_none() { return false; }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.map_err(|_| "The previous provider service is still exiting. Wait a moment before starting it again.".to_string())?;
        if already_running { return start_connected_provider(&state.data_dir).await; }
        let worker = state.clone();
        tokio::task::spawn_blocking(move || persistent_paths(&worker)).await.map_err(|error|error.to_string())??;
        let began=std::time::SystemTime::now();
        let result = tokio::time::timeout(Duration::from_secs(15), async {
            let connection = tokio::time::timeout(Duration::from_secs(5), tokio::net::UnixStream::connect(activation_path()))
                .await.map_err(|_| "The provider activation connection timed out".to_string())?
                .map_err(|error| format!("Cannot activate the provider service: {error}"))?;
            drop(connection);
            loop {
                if let Ok(Some(Ok(_))) = tokio::time::timeout(Duration::from_secs(1), forward::<Value>(&state.data_dir, "ping", json!({}))).await { return Ok::<(),String>(()); }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.unwrap_or_else(|_| Err("The provider service did not open its control channel".into()));
        match result {
            // IPC readiness does not imply inference is on. Send the same
            // idempotent Start used for an already connected owner after the
            // channel deadline, so first-use Metal setup keeps its own budget.
            Ok(()) => start_connected_provider(&state.data_dir).await,
            Err(error) => Err(start_failure(&state, &error, began).await),
        }
    } else {
        if let Some(result) = super::forward_owner_shutdown(&state.data_dir).await {
            result?;
        } else if let Some(pid) = launchd_description().await.as_deref().and_then(job_pid) {
            // A crashed/unresponsive startup still belongs to the normal user;
            // SIGTERM is already authorized by the kernel, without elevation.
            if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                return Err(format!(
                    "Cannot stop the provider service: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        unix::wait_for_shutdown(&state.data_dir).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while launchd_description()
            .await
            .as_deref()
            .and_then(job_pid)
            .is_some()
        {
            if tokio::time::Instant::now() >= deadline {
                return Err("The provider service is still stopping".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }
}

pub(super) async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
    let existing = system_status(&state.data_dir).await;
    let system_artifacts = [
        plist_path(),
        activation_path()
            .parent()
            .expect("activation has a parent")
            .to_path_buf(),
        PathBuf::from(format!("/private/var/log/h-studio-{}", uid())),
    ]
    .iter()
    .any(|path| fs::symlink_metadata(path).is_ok());
    if !existing.installed && !system_artifacts {
        let mut result = existing;
        if let Err(error) = cleanup_private_installation(&state.data_dir) {
            result.warning = Some(error);
        }
        return Ok(result);
    }
    if let Err(mut message) = administrative_action(&state, "remove").await {
        let uncertain = state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire);
        let restored = system_status(&state.data_dir).await;
        // A rolled-back uninstall reloads the old job. If it had been started
        // manually with boot startup off, RunAtLoad correctly stays idle; restore
        // that prior running state through the same unprivileged Start path.
        if !uncertain && existing.active && restored.installed && restored.control_ready {
            if let Err(error) = runner_action(state.clone(), true).await {
                message = format!("{message}. The installed service was restored, but its previous running state could not be restored: {error}");
            }
        }
        return Err(RemovalError {
            message,
            restore_login: !uncertain && restored.installed,
            registration_removed: false,
        });
    }
    state
        .gui_service_uncertain
        .store(false, std::sync::atomic::Ordering::Release);
    let mut result = system_status(&state.data_dir).await;
    if result.installed || launchd_description().await.is_some() {
        state
            .gui_service_uncertain
            .store(true, std::sync::atomic::Ordering::Release);
        return Err(RemovalError { message: "macOS has not confirmed provider service removal. Check setup before starting it again.".into(), restore_login: false, registration_removed: false });
    }
    if let Err(error) = unix::wait_for_shutdown(&state.data_dir).await {
        result.warning = Some(format!(
            "The service was removed, but its process has not finished exiting: {error}"
        ));
        // An exiting runner may still be executing its staged binary. Keep
        // that cache until a subsequent removal confirms it has stopped.
        return Ok(result);
    }
    if let Err(error) = cleanup_private_installation(&state.data_dir) {
        result.warning = Some(error);
    }
    Ok(result)
}

/// Remove only files created for launchd integration, after its process exits.
/// Unknown files, model weights, source trees and symlink targets are retained.
fn cleanup_private_installation(data_dir: &Path) -> Result<(), String> {
    let service = data_dir.join("service");
    let metadata = match fs::symlink_metadata(&service) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "Cannot inspect the removed service's files: {error}"
            ))
        }
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() || metadata.uid() != uid() {
        return Err("The service was removed, but an unexpected service cache was retained".into());
    }
    let remove_file = |path: &Path| -> Result<(), String> {
        match fs::symlink_metadata(path) {
            Ok(value)
                if value.is_file() && !value.file_type().is_symlink() && value.uid() == uid() =>
            {
                fs::remove_file(path)
                    .map_err(|error| format!("Cannot remove {}: {error}", path.display()))
            }
            Ok(_) => Ok(()), // Never traverse a replacement or foreign file.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    };
    let current = service.join("managed-runtime");
    match fs::symlink_metadata(&current) {
        Ok(value) if value.file_type().is_symlink() && value.uid() == uid() => {
            fs::remove_file(&current).map_err(|error| error.to_string())?;
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
        _ => {}
    }
    let generations = service.join("runtime-generations");
    if fs::symlink_metadata(&generations).is_ok_and(|value| {
        value.is_dir() && !value.file_type().is_symlink() && value.uid() == uid()
    }) {
        for entry in fs::read_dir(&generations).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err() {
                continue;
            }
            let generation = entry.path();
            if !fs::symlink_metadata(&generation).is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink() && metadata.uid() == uid()) {
                continue;
            }
            if let Some(stamp) = read_source_stamp(&generation).filter(|stamp| stamp.get("appBundle").is_some()) {
                if bundle::cleanup(&generation, &stamp)? {
                    remove_file(&generation.join("source-stamp.json"))?;
                    let _ = fs::remove_dir(&generation);
                    continue;
                }
            }
            let resources = generation.join("resources");
            let runtimes = resources.join("runtimes");
            let owned_directory = |path: &Path| {
                fs::symlink_metadata(path).is_ok_and(|value| {
                    value.is_dir() && !value.file_type().is_symlink() && value.uid() == uid()
                })
            };
            if !owned_directory(&generation)
                || !owned_directory(&resources)
                || !owned_directory(&runtimes)
            {
                continue;
            }
            let manifest_path = runtimes.join("runtime-manifest.json");
            let manifest = fs::symlink_metadata(&manifest_path)
                .ok()
                .filter(|value| {
                    value.is_file()
                        && !value.file_type().is_symlink()
                        && value.uid() == uid()
                        && value.len() <= 256 * 1024
                })
                .and_then(|_| fs::read(&manifest_path).ok())
                .and_then(|value| serde_json::from_slice::<Value>(&value).ok());
            let Some(manifest) = manifest
                .filter(|value| value.get("platform").and_then(Value::as_str) == Some("darwin"))
            else {
                continue;
            };
            let Some(files) = manifest
                .get("files")
                .and_then(Value::as_object)
                .filter(|files| !files.is_empty() && files.len() <= 1024)
            else {
                continue;
            };
            for name in files.keys() {
                let relative = Path::new(name);
                if relative.as_os_str().is_empty()
                    || !relative
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_)))
                    || relative
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
                {
                    continue;
                }
                let destination = runtimes.join(relative);
                let mut parent = destination.parent();
                let mut protected = true;
                while let Some(path) = parent {
                    if path == runtimes {
                        break;
                    }
                    if !owned_directory(path) {
                        protected = false;
                        break;
                    }
                    parent = path.parent();
                }
                if protected {
                    remove_file(&destination)?;
                    // Only empty, already inspected runtime subdirectories.
                    let mut parent = destination.parent();
                    while let Some(path) = parent {
                        if path == runtimes {
                            break;
                        }
                        let _ = fs::remove_dir(path);
                        parent = path.parent();
                    }
                }
            }
            let chat = resources.join("chat");
            let image = resources.join("image-runtime");
            if owned_directory(&image) {
                for file in ["runtime-manifest.json", "LICENSE", "THIRD-PARTY-NOTICES.txt"] { remove_file(&image.join(file))?; }
                for backend in ["cpu", "metal"] {
                    let directory = image.join(backend);
                    if owned_directory(&directory) {
                        remove_file(&directory.join("sd-cli"))?;
                        let _ = fs::remove_dir(directory);
                    }
                }
                let _ = fs::remove_dir(image);
            }
            if owned_directory(&chat) {
                let stamp = generation.join("source-stamp.json");
                let recorded = fs::symlink_metadata(&stamp).ok().filter(|value| value.is_file() && !value.file_type().is_symlink() && value.uid() == uid() && value.len() <= 1024 * 1024)
                    .and_then(|_| fs::read(&stamp).ok()).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
                if let Some(names) = recorded.as_ref().and_then(|value| value["chatFiles"].as_object()).filter(|files| files.len() <= 2048) {
                    for name in names.keys() {
                        let relative = Path::new(name);
                        if relative.as_os_str().is_empty() || !relative.components().all(|part| matches!(part, std::path::Component::Normal(_))) || relative.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("gguf")) { continue; }
                        let destination = chat.join(relative);
                        let mut parent = destination.parent();
                        let mut safe = true;
                        while let Some(path) = parent { if path == chat { break; }
            if !owned_directory(path) { safe = false; break; } parent = path.parent(); }
                        if safe {
                            remove_file(&destination)?;
                            let mut parent = destination.parent();
                            while let Some(path) = parent { if path == chat { break; } let _ = fs::remove_dir(path); parent = path.parent(); }
                        }
                    }
                }
                let _ = fs::remove_dir(&chat);
            }
            remove_file(&manifest_path)?;
            remove_file(&generation.join("h-studio"))?;
            remove_file(&generation.join("source-stamp.json"))?;
            for directory in [&runtimes, &resources, &generation] {
                let _ = fs::remove_dir(directory);
            }
        }
        let _ = fs::remove_dir(&generations);
    }
    for name in [
        "run-at-boot",
        "launchd-boot-check",
        "install-macos-service.sh",
    ] {
        remove_file(&service.join(name))?;
    }
    // Unix IPC files are removed by their owning daemon on shutdown. Removing
    // an empty cache is safe; a live desktop runner or unknown files keep it.
    let _ = fs::remove_dir(&service);
    Ok(())
}

fn launchd_should_start(boot: bool, activation: bool) -> bool {
    boot || activation
}

fn consume_activations(listener: &UnixListener) -> Result<bool, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let mut activated = false;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let mut peer_uid = 0;
                let mut peer_gid = 0;
                if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut peer_uid, &mut peer_gid) }
                    == 0
                    && peer_uid == uid()
                {
                    activated = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(activated),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Cannot consume launchd activation: {error}")),
        }
    }
}

/// Called before constructing CoreState or initializing any desktop framework.
/// `--launchd-managed` cannot be used outside the actual registered launchd job.
pub(super) fn run_launchd_headless(mut arguments: Vec<String>) -> Result<(), String> {
    if uid() == 0 {
        return Err("The provider service must run as its normal user, never root".into());
    }
    let positions: Vec<usize> = arguments
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (value == "--launchd-managed").then_some(index))
        .collect();
    if positions.len() != 1 {
        return Err("Expected one --launchd-managed argument".into());
    }
    arguments.remove(positions[0]);
    let data = arguments
        .windows(2)
        .find(|pair| pair[0] == "--data-dir")
        .map(|pair| PathBuf::from(&pair[1]))
        .filter(|path| path.is_absolute())
        .ok_or("Managed provider requires an absolute data directory")?;
    #[link(name = "System")]
    unsafe extern "C" {
        fn launch_activate_socket(
            name: *const libc::c_char,
            fds: *mut *mut libc::c_int,
            count: *mut libc::size_t,
        ) -> libc::c_int;
    }
    let mut fds: *mut libc::c_int = std::ptr::null_mut();
    let mut count = 0;
    let error = unsafe { launch_activate_socket(c"Activation".as_ptr(), &mut fds, &mut count) };
    if error != 0 {
        return Err(format!(
            "This provider must be started by its installed launchd service: {}",
            std::io::Error::from_raw_os_error(error)
        ));
    }
    if fds.is_null() || count != 1 {
        if !fds.is_null() {
            for index in 0..count {
                unsafe {
                    libc::close(*fds.add(index));
                }
            }
            unsafe {
                libc::free(fds.cast());
            }
        }
        return Err("launchd supplied an unexpected provider activation socket".into());
    }
    let fd = unsafe { *fds };
    unsafe {
        libc::free(fds.cast());
    }
    let listener = unsafe { UnixListener::from_raw_fd(fd) };
    let activation = consume_activations(&listener)?;
    record_boot_check(&data)?;
    if launchd_should_start(boot_enabled(&data), activation) {
        // Another app instance may request Start while initialization is still
        // in flight. Drain those redundant connections throughout this lifetime
        // so launchd has no pending event that would undo an explicit Stop.
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let draining = finished.clone();
        let thread = std::thread::spawn(move || {
            while !draining.load(std::sync::atomic::Ordering::Acquire) {
                let _ = consume_activations(&listener);
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = consume_activations(&listener);
        });
        let result = unix::run_headless(arguments);
        finished.store(true, std::sync::atomic::Ordering::Release);
        let _ = thread.join();
        result
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installation_fixture(data: &Path, comment: &str) -> Vec<u8> {
        let data = xml_escape(&data.to_string_lossy());
        format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
{comment}
<plist version="1.0"><dict>
<key>Label</key><string>io.hstudio.runner.501</string>
<key>UserName</key><string>qa</string>
<key>ProgramArguments</key><array>
<string>{data}/service/managed-runtime/h-studio</string><string>--headless</string><string>--launchd-managed</string>
<string>--resources</string><string>{data}/service/managed-runtime/resources</string>
<string>--data-dir</string><string>{data}</string>
</array>
<key>WorkingDirectory</key><string>{data}</string>
<key>Sockets</key><dict><key>Activation</key><dict>
<key>SockPathName</key><string>/private/var/db/h-studio-501/activation.sock</string>
<key>SockFamily</key><string>Unix</string><key>SockType</key><string>stream</string>
<key>SockPathOwner</key><integer>501</integer><key>SockPathMode</key><integer>384</integer>
</dict></dict></dict></plist>"#).into_bytes()
    }

    #[test]
    fn protected_installation_identity_ignores_brand_comments() {
        let data = Path::new("/Users/qa/Library/Application Support/hStudio & tests");
        for comment in ["<!-- H Studio launchd service; UID=501; version=1 -->", "<!-- hStudio launchd service; UID=501; version=1 -->", ""] {
            let configuration = parse_plist(&installation_fixture(data, comment)).unwrap();
            assert!(installation_identity(&configuration, data, 501, "qa"));
        }
        assert!(parse_plist(b"not a property list").is_none());
    }

    #[test]
    fn installation_identity_rejects_other_users_paths_and_execution_overrides() {
        let data = Path::new("/Users/qa/Library/Application Support/hStudio");
        let original = parse_plist(&installation_fixture(data, "")).unwrap();
        let changes = [
            ("/Label", json!("io.hstudio.runner.502")),
            ("/UserName", json!("another-user")),
            ("/ProgramArguments/0", json!("/other/executable")),
            ("/ProgramArguments/2", json!("--other-mode")),
            ("/ProgramArguments/4", json!("/other/resources")),
            ("/ProgramArguments/6", json!("/other/data")),
            ("/WorkingDirectory", json!("/other/data")),
            ("/Sockets/Activation/SockPathName", json!("/private/var/db/another-service/activation.sock")),
            ("/Sockets/Activation/SockPathOwner", json!(502)),
            ("/Sockets/Activation/SockPathMode", json!(0o666)),
        ];
        for (pointer, value) in changes {
            let mut changed = original.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(!installation_identity(&changed, data, 501, "qa"), "{pointer}");
        }
        for field in ["Program", "GroupName", "RootDirectory"] {
            let mut changed = original.clone();
            changed[field] = json!("unexpected override");
            assert!(!installation_identity(&changed, data, 501, "qa"), "{field}");
        }
        let mut changed = original.clone();
        changed["ProgramArguments"].as_array_mut().unwrap().push(json!("--unexpected"));
        assert!(!installation_identity(&changed, data, 501, "qa"));
        assert!(!installation_identity(&original, data, 502, "qa"));
        assert!(!installation_identity(&original, Path::new("/other/data"), 501, "qa"));
    }

    #[test]
    fn boot_check_starts_only_for_an_enabled_preference_or_explicit_activation() {
        assert!(!launchd_should_start(false, false));
        assert!(launchd_should_start(true, false));
        assert!(launchd_should_start(false, true));
        assert!(launchd_should_start(true, true));
    }

    #[test]
    fn boot_preference_is_private_and_can_be_changed_without_installing_anything() {
        let directory = std::env::temp_dir().join(format!(
            "h-studio-launchd-marker-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&directory).unwrap();
        assert!(!boot_enabled(&directory));
        set_boot_enabled(&directory, true).unwrap();
        assert!(boot_enabled(&directory));
        assert_eq!(
            fs::metadata(marker(&directory)).unwrap().mode() & 0o777,
            0o600
        );
        set_boot_enabled(&directory, false).unwrap();
        assert!(!boot_enabled(&directory));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn activation_connection_is_consumed_so_stopping_does_not_relaunch_the_runner() {
        let directory = PathBuf::from("/tmp").join(format!("ld-launchd-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("activation.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let probe = listener.try_clone().unwrap();
        let stream = std::os::unix::net::UnixStream::connect(path).unwrap();
        assert!(consume_activations(&listener).unwrap());
        assert!(!consume_activations(&probe).unwrap());
        drop(stream);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn native_authorization_preserves_shell_metacharacters_as_literal_arguments() {
        assert_eq!(shell_quote("a'b $HOME `cmd`"), "'a'\\''b $HOME `cmd`'");
        assert_eq!(
            applescript_literal("say \"hello\" \\ path"),
            "\"say \\\"hello\\\" \\\\ path\""
        );
        assert_eq!(
            xml_escape("Qwen & <model> \" '"),
            "Qwen &amp; &lt;model&gt; &quot; &apos;"
        );
    }

    fn staged_fixture() -> (PathBuf, PathBuf, PathBuf) {
        use sha2::{Digest, Sha256};
        let root = std::env::temp_dir().join(format!("ld-runtime-stage-{}", uuid::Uuid::new_v4()));
        let runtime = root.join("source/resources/runtimes");
        fs::create_dir_all(&runtime).unwrap();
        let chat = root.join("source/resources/chat");
        fs::create_dir_all(chat.join("assets")).unwrap();
        fs::write(chat.join("index.html"), b"<html>chat</html>").unwrap();
        fs::write(chat.join("assets/app.js"), b"console.log('chat')").unwrap();
        let executable = root.join("source/h-studio");
        fs::write(&executable, b"first app binary").unwrap();
        fs::write(runtime.join("llama-server"), b"runtime binary").unwrap();
        fs::set_permissions(
            runtime.join("llama-server"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let manifest = json!({"platform":"darwin", "files":{"llama-server":format!("{:x}", Sha256::digest(b"runtime binary"))}});
        fs::write(
            runtime.join("runtime-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        (root, executable, runtime.join("llama-server"))
    }

    #[test]
    fn explicit_start_requires_protected_registration_but_not_cached_boot_proof() {
        assert!(start_registration_issue(true, true, true, None).is_none());
        for (installed, socket, loaded) in [(false, true, true), (true, false, true), (true, true, false)] {
            assert!(start_registration_issue(installed, socket, loaded, None).is_some());
        }
        assert_eq!(start_registration_issue(true, true, true, Some("The service log is not writable")).as_deref(), Some("The service log is not writable"));
        assert!(start_registration_issue(false, false, false, None).unwrap().contains("Complete provider service setup"));
        assert!(start_registration_issue(true, false, true, None).unwrap().contains("activation socket"));
        assert!(start_registration_issue(true, true, false, None).unwrap().contains("launchd registration"));
    }

    #[test]
    fn boot_confirmation_belongs_to_one_runtime_generation_and_survives_stop() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let chat = root.join("source/resources/chat");
        stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        assert!(!boot_check_completed(&data));
        record_boot_check(&data).unwrap();
        assert!(boot_check_completed(&data));
        // No control socket is required after a successful, deliberate Stop.
        assert!(!daemon_available(&data));
        assert!(boot_check_completed(&data));
        fs::write(&executable, b"updated app binary").unwrap();
        stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        assert!(!boot_check_completed(&data), "a previous generation cannot validate its replacement");
        record_boot_check(&data).unwrap();
        assert!(boot_check_completed(&data));
        fs::write(boot_check_path(&data), format!("{}\n", std::process::id())).unwrap();
        assert!(!boot_check_completed(&data), "an unbound legacy PID is not readiness proof");
        assert!(start_registration_issue(true, true, true, None).is_none(), "a legacy boot record cannot prevent explicit Start from refreshing the private runtime");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn signed_bundle_staging_preserves_the_envelope_aliases_and_safe_cleanup() {
        let (root, executable, runtime) = staged_fixture();
        let app = root.join("source/hStudio.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::rename(root.join("source/resources"), app.join("Contents/Resources")).unwrap();
        let main = root.join("fixture.c");
        fs::write(&main, b"int main(void) { return 0; }\n").unwrap();
        let compiled = std::process::Command::new("/usr/bin/cc")
            .args(["-x", "c", "-o"]).arg(app.join("Contents/MacOS/h-studio")).arg(&main).output().unwrap();
        assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
        fs::write(app.join("Contents/Info.plist"), r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.hstudio.stage-test</string><key>CFBundleExecutable</key><string>h-studio</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#).unwrap();
        // Sign only this synthetic fixture; production never re-signs a bundle.
        let signed=std::process::Command::new("/usr/bin/codesign").args(["--force","--deep","--sign","-"]).arg(&app).output().unwrap();
        assert!(signed.status.success(), "{}",String::from_utf8_lossy(&signed.stderr));
        let source = app.join("Contents/MacOS/h-studio");
        let app_runtime=app.join("Contents/Resources/runtimes/llama-server");
        let chat=app.join("Contents/Resources/chat");
        let original=fs::read(&source).unwrap();
        let data=root.join("data");
        let (installed,resources)=stage_runtime(&data,&source,&app_runtime,&chat).unwrap();
        let generation=fs::canonicalize(installed.parent().unwrap()).unwrap();
        assert!(fs::symlink_metadata(&installed).unwrap().file_type().is_symlink());
        assert!(fs::symlink_metadata(&resources).unwrap().file_type().is_symlink());
        bundle::verify(&generation.join("hStudio.app")).unwrap();
        assert!(std::process::Command::new(&installed).status().unwrap().success());
        assert!(generation_contains_only_managed_files(&generation));
        assert_eq!(fs::read(&source).unwrap(),original);
        fs::write(generation.join("hStudio.app/Contents/Resources/keep.gguf"),b"user model").unwrap();
        assert!(!generation_contains_only_managed_files(&generation));
        cleanup_private_installation(&data).unwrap();
        assert_eq!(fs::read(generation.join("hStudio.app/Contents/Resources/keep.gguf")).unwrap(),b"user model");
        assert!(!generation.join("h-studio").exists());
        assert!(source.exists());
        assert!(executable.exists());
        assert!(!runtime.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Requires a real signed hStudio.app; set HSTUDIO_TEST_APP_BUNDLE or install it in /Applications"]
    fn published_app_staging_keeps_its_real_signature_and_can_execute_through_the_alias() {
        let app = std::env::var_os("HSTUDIO_TEST_APP_BUNDLE").map(PathBuf::from).unwrap_or_else(||PathBuf::from("/Applications/hStudio.app"));
        let source=app.join("Contents/MacOS/h-studio");
        let runtime=app.join("Contents/Resources/runtimes/llama-server");
        let chat=app.join("Contents/Resources/chat");
        let root=std::env::temp_dir().join(format!("hstudio-published-stage-{}",uuid::Uuid::new_v4()));
        let before=runtime_file_hash(&source,4*1024*1024*1024).unwrap();
        let (installed,resources)=stage_runtime(&root,&source,&runtime,&chat).unwrap();
        let generation=fs::canonicalize(installed.parent().unwrap()).unwrap();
        bundle::verify(&generation.join("hStudio.app")).unwrap();
        let output=std::process::Command::new(&installed).args(["--headless","--launchd-managed","--resources"]).arg(resources).arg("--data-dir").arg(&root).output().unwrap();
        assert_eq!(output.status.code(),Some(1),"{}",String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stderr).contains("installed launchd service"),"The copied signed executable must reach Rust before rejecting a launch outside launchd");
        assert_eq!(runtime_file_hash(&source,4*1024*1024*1024).unwrap(),before);
        cleanup_private_installation(&root).unwrap();
        assert!(!root.join("service").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn staging_verifies_only_runtime_files_and_prunes_known_generations() {
        let (root, executable, runtime) = staged_fixture();
        fs::write(
            runtime.parent().unwrap().join("private-model.gguf"),
            b"do not copy",
        )
        .unwrap();
        let data = root.join("data");
        let (first, resources) = stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first app binary");
        assert_eq!(
            fs::read(resources.join("runtimes/llama-server")).unwrap(),
            b"runtime binary"
        );
        assert!(!resources.join("runtimes/private-model.gguf").exists());
        assert_eq!(fs::read(resources.join("chat/index.html")).unwrap(), b"<html>chat</html>");
        assert_eq!(fs::read(resources.join("chat/assets/app.js")).unwrap(), b"console.log('chat')");
        let generation = fs::canonicalize(first.parent().unwrap()).unwrap();
        stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        assert_eq!(
            fs::canonicalize(first.parent().unwrap()).unwrap(),
            generation,
            "unchanged builds reuse the verified runtime copy"
        );
        fs::remove_file(resources.join("runtimes/runtime-manifest.json")).unwrap();
        stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        assert!(
            resources.join("runtimes/runtime-manifest.json").is_file(),
            "missing private runtime files can be restored without reinstalling the OS job"
        );
        fs::write(&executable, b"second changed app binary").unwrap();
        stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        fs::write(&executable, b"third changed app binary again").unwrap();
        stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"third changed app binary again");
        assert_eq!(
            fs::read_dir(data.join("service/runtime-generations"))
                .unwrap()
                .filter(|entry| generation_contains_only_managed_files(&entry.as_ref().unwrap().path()))
                .count(),
            2,
            "the active and previous fully managed generations are retained"
        );
        assert!(generation.is_dir(), "an incomplete old generation is preserved when its manifest cannot identify safe removal");
        assert_eq!(
            fs::read(runtime.parent().unwrap().join("private-model.gguf")).unwrap(),
            b"do not copy"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires the verified macOS image runtime in the source resources"]
    fn source_service_stages_and_removes_its_image_runtime() {
        let (root, executable, runtime) = staged_fixture();
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let files = crate::image_generation::service_assets(&bundled).unwrap();
        assert!(!files.is_empty());
        let source_resources = root.join("source/resources");
        for (name, hash) in &files {
            copy_runtime_file(&bundled.join(name), &source_resources.join(name), Some(hash), name.ends_with("/sd-cli")).unwrap();
        }
        let data = root.join("data");
        let (installed, resources) = stage_runtime(&data, &executable, &runtime, &source_resources.join("chat")).unwrap();
        let generation = fs::canonicalize(installed.parent().unwrap()).unwrap();
        assert_eq!(crate::image_generation::service_assets(&resources).unwrap(), files);
        assert!(generation_contains_only_managed_files(&generation));
        cleanup_private_installation(&data).unwrap();
        assert!(!generation.join("resources/image-runtime").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chat_asset_changes_and_missing_files_refresh_the_staged_service() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let chat = root.join("source/resources/chat");
        let (_, resources) = stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        let first = fs::canonicalize(&resources).unwrap();
        fs::write(chat.join("assets/app.js"), b"updated chat").unwrap();
        stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        assert_ne!(fs::canonicalize(&resources).unwrap(), first);
        assert_eq!(fs::read(resources.join("chat/assets/app.js")).unwrap(), b"updated chat");
        fs::remove_file(resources.join("chat/index.html")).unwrap();
        stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        assert!(resources.join("chat/index.html").is_file());
        std::os::unix::fs::symlink(&executable, chat.join("private-link")).unwrap();
        assert!(stage_runtime(&data, &executable, &runtime, &chat).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn generation_pruning_preserves_user_models_unknown_files_and_links() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let chat = root.join("source/resources/chat");
        let (installed, _) = stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        let original = fs::canonicalize(installed.parent().unwrap()).unwrap();
        fs::write(original.join("private-model.gguf"), b"keep this model").unwrap();
        fs::write(original.join("notes.txt"), b"keep user notes").unwrap();
        std::os::unix::fs::symlink(&executable, original.join("my-source-link")).unwrap();
        assert!(!generation_contains_only_managed_files(&original));
        for version in 2..=4 {
            fs::write(&executable, format!("changed app version {version}")).unwrap();
            stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        }
        assert_eq!(fs::read(original.join("private-model.gguf")).unwrap(), b"keep this model");
        assert_eq!(fs::read(original.join("notes.txt")).unwrap(), b"keep user notes");
        assert!(fs::symlink_metadata(original.join("my-source-link")).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&executable).unwrap(), b"changed app version 4");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn staging_repairs_corrupted_cached_executable_runtime_and_chat_assets() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let chat = root.join("source/resources/chat");
        let (installed, resources) = stage_runtime(&data, &executable, &runtime, &chat).unwrap();
        for (path, expected) in [
            (installed.clone(), b"first app binary".as_slice()),
            (resources.join("runtimes/llama-server"), b"runtime binary".as_slice()),
            (resources.join("chat/assets/app.js"), b"console.log('chat')".as_slice()),
        ] {
            let previous = fs::canonicalize(installed.parent().unwrap()).unwrap();
            fs::write(&path, b"damaged cached copy").unwrap();
            stage_runtime(&data, &executable, &runtime, &chat).unwrap();
            assert_ne!(fs::canonicalize(installed.parent().unwrap()).unwrap(), previous);
            assert_eq!(fs::read(path).unwrap(), expected);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_staging_preserves_the_previous_runtime_and_source_files() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let (installed, _) = stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        let previous = fs::canonicalize(installed.parent().unwrap()).unwrap();
        fs::write(&executable, b"changed app source").unwrap();
        fs::write(&runtime, b"corrupt runtime").unwrap();
        assert!(stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).is_err());
        assert_eq!(
            fs::canonicalize(installed.parent().unwrap()).unwrap(),
            previous
        );
        assert_eq!(fs::read(installed).unwrap(), b"first app binary");
        assert_eq!(fs::read(executable).unwrap(), b"changed app source");
        assert_eq!(
            fs::read_dir(data.join("service/runtime-generations"))
                .unwrap()
                .count(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_private_service_cache_preserves_models_data_and_unknown_files() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let (installed, _) = stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        let generation = fs::canonicalize(installed.parent().unwrap()).unwrap();
        let models = data.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("keep.gguf"), b"model bytes").unwrap();
        fs::write(data.join("settings.json"), b"settings and credentials").unwrap();
        fs::write(
            generation.join("resources/runtimes/keep.gguf"),
            b"user-added model",
        )
        .unwrap();
        fs::write(data.join("service/keep-user-file"), b"unknown data").unwrap();
        for name in [
            "run-at-boot",
            "launchd-boot-check",
            "install-macos-service.sh",
        ] {
            fs::write(data.join("service").join(name), b"managed helper").unwrap();
        }
        cleanup_private_installation(&data).unwrap();
        assert!(!data.join("service/managed-runtime").exists());
        assert!(!generation.join("h-studio").exists());
        assert!(!generation.join("source-stamp.json").exists());
        assert!(!generation.join("resources/runtimes/llama-server").exists());
        assert_eq!(fs::read(models.join("keep.gguf")).unwrap(), b"model bytes");
        assert_eq!(
            fs::read(data.join("settings.json")).unwrap(),
            b"settings and credentials"
        );
        assert_eq!(
            fs::read(generation.join("resources/runtimes/keep.gguf")).unwrap(),
            b"user-added model"
        );
        assert_eq!(
            fs::read(data.join("service/keep-user-file")).unwrap(),
            b"unknown data"
        );
        assert!(runtime.exists() && executable.exists());
        cleanup_private_installation(&data).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_service_cleanup_removes_an_unmodified_generation_without_following_aliases() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        stage_runtime(&data, &executable, &runtime, &root.join("source/resources/chat")).unwrap();
        cleanup_private_installation(&data).unwrap();
        assert!(!data.join("service").exists());
        let model_directory = root.join("private-models");
        fs::create_dir_all(&model_directory).unwrap();
        fs::write(model_directory.join("keep.gguf"), b"private model").unwrap();
        std::os::unix::fs::symlink(&model_directory, data.join("service")).unwrap();
        assert!(cleanup_private_installation(&data).is_err());
        assert_eq!(
            fs::read(model_directory.join("keep.gguf")).unwrap(),
            b"private model"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundle_cleanup_never_follows_a_replacement_generation_link() {
        let root=std::env::temp_dir().join(format!("hstudio-cleanup-alias-{}",uuid::Uuid::new_v4()));
        let outside=root.join("outside");
        fs::create_dir_all(outside.join("hStudio.app/Contents")).unwrap();
        fs::write(outside.join("hStudio.app/Contents/keep.txt"),b"keep").unwrap();
        let hash=runtime_file_hash(&outside.join("hStudio.app/Contents/keep.txt"),1024).unwrap();
        fs::write(outside.join("source-stamp.json"),json!({"appBundle":{"directory":"hStudio.app","nodes":{"Contents":{"kind":"directory"},"Contents/keep.txt":{"kind":"file","sha256":hash}}}}).to_string()).unwrap();
        let data=root.join("data");
        fs::create_dir_all(data.join("service/runtime-generations")).unwrap();
        std::os::unix::fs::symlink(&outside,data.join("service/runtime-generations").join(uuid::Uuid::new_v4().to_string())).unwrap();
        cleanup_private_installation(&data).unwrap();
        assert_eq!(fs::read(outside.join("hStudio.app/Contents/keep.txt")).unwrap(),b"keep");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn macos_installer_uses_normal_user_and_restarts_only_unsuccessful_owner_exits() {
        assert!(INSTALLER.contains("<key>UserName</key>"));
        assert!(INSTALLER.contains("<key>SockPathOwner</key><integer>$target_uid</integer>"));
        assert!(INSTALLER.contains("<key>SockPathMode</key><integer>384</integer>"));
        assert!(INSTALLER.contains("<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>"));
        assert!(INSTALLER.contains("<key>ThrottleInterval</key><integer>10</integer>"));
        assert!(!INSTALLER.contains("<key>KeepAlive</key><true/>"));
        assert!(INSTALLER.contains("<key>RunAtLoad</key><true/>"));
        assert!(!INSTALLER.contains("NOPASSWD"));
    }
}
