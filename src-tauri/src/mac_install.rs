//! Initial DMG installation is a Finder drag, separate from in-app updates.
//! Only a verified, mounted installer matching this installed bundle may be ejected.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const BUNDLE_ID: &str = "io.hstudio.desktop";
const MAX_CAPTURE: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct BundleIdentity {
    identifier: String,
    version: String,
    build: String,
    executable: String,
    executable_hash: String,
    seal_hash: String,
    info_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ImageFile {
    path: PathBuf,
    device: u64,
    inode: u64,
    size: u64,
    modified: i64,
    modified_ns: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MountedInstaller {
    image: ImageFile,
    mount: PathBuf,
    device: String,
    bundle: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct CompletionHistory {
    images: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
struct UpdateRestart {
    bundle: PathBuf,
    issued: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CleanupChoice {
    Keep,
    Eject,
    EjectAndTrash,
}

/// Runs before the desktop, provider or single-instance plugin is constructed.
/// Startup problems must never prevent an installed app from opening.
pub(crate) fn before_desktop_launch(arguments: &[String]) -> bool {
    if skip_installation(cfg!(debug_assertions), arguments) || consume_update_restart() {
        return true;
    }
    match initial_installation() {
        Ok(should_run) => should_run,
        Err(error) => {
            eprintln!("hStudio installer: {error}");
            true
        }
    }
}

/// Tauri relaunches through LaunchServices, which need not inherit environment
/// variables. A short-lived receipt skips the next installed GUI launch only.
pub(crate) fn record_updater_restart() -> Result<(), String> {
    let home = user_home().ok_or("The user's home folder is unavailable")?;
    let bundle = std::env::current_exe()
        .ok()
        .and_then(|path| bundle_containing_executable(&path))
        .ok_or("The updated application bundle is unavailable")?;
    let issued = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    let path =
        home.join("Library/Application Support/io.hstudio.desktop/installer-update-restart.json");
    write_private_json(&path, &UpdateRestart { bundle, issued })
}

fn consume_update_restart() -> bool {
    let Some(home) = user_home() else {
        return false;
    };
    let path =
        home.join("Library/Application Support/io.hstudio.desktop/installer-update-restart.json");
    let bundle = std::env::current_exe()
        .ok()
        .and_then(|path| bundle_containing_executable(&path));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|time| time.as_secs());
    consume_update_restart_at(&path, bundle.as_deref(), now)
}

fn consume_update_restart_at(path: &Path, bundle: Option<&Path>, now: Option<u64>) -> bool {
    let Some(bytes) = private_file_bytes(&path, 16 * 1024) else {
        return false;
    };
    let Ok(receipt) = serde_json::from_slice::<UpdateRestart>(&bytes) else {
        let _ = fs::remove_file(path);
        return false;
    };
    if !now.is_some_and(|now| now >= receipt.issued && now - receipt.issued <= 600) {
        let _ = fs::remove_file(path);
        return false;
    }
    if bundle != Some(receipt.bundle.as_path()) {
        return false;
    }
    fs::remove_file(path).is_ok()
}

fn skip_installation(debug_build: bool, arguments: &[String]) -> bool {
    debug_build
        || arguments
            .iter()
            .any(|argument| matches!(argument.as_str(), "--autostart" | "--headless"))
}

fn initial_installation() -> Result<bool, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let Some(bundle) = bundle_containing_executable(&executable) else {
        return Ok(true);
    };
    let Some(home) = user_home() else {
        return Ok(true);
    };
    if requires_installation(
        &bundle,
        &home,
        read_only_filesystem(&bundle).unwrap_or(false),
    ) {
        // Gatekeeper can run a DMG app from another read-only mount. The public
        // statfs check protects that case without private translocation APIs or
        // trying to reconstruct its original path.
        let images = mounted_images().unwrap_or_default();
        let matching: Vec<_> = bundle_identity(&bundle)
            .map(|identity| {
                images
                    .into_iter()
                    .filter(|image| bundle_identity(&image.bundle).as_ref() == Some(&identity))
                    .collect()
            })
            .unwrap_or_default();
        let installer = (matching.len() == 1).then(|| &matching[0]);
        let action = if installer.is_some() {
            "Show installer"
        } else {
            "Open Applications"
        };
        let button = native_dialog(
            "Install hStudio",
            "Drag hStudio to Applications, then open hStudio from Applications.",
            &["Quit", action],
        )
        .unwrap_or_else(|error| {
            eprintln!("hStudio installer: {error}");
            "Quit".into()
        });
        if button == action {
            let location = installer
                .map(|installer| installer.mount.as_path())
                .unwrap_or(Path::new("/Applications"));
            let _ = Command::new("/usr/bin/open").arg(location).status();
        }
        return Ok(false);
    }
    // In particular, a release bundle in a developer's target directory is not
    // an installation. Avoid hashing/verifying a full bundle on normal launches.
    if !is_installed_location(&bundle, &home) {
        return Ok(true);
    }
    let images = mounted_images()?;
    if images.is_empty() {
        return Ok(true);
    }
    let Some(identity) = bundle_identity(&bundle) else {
        return Ok(true);
    };
    let images: Vec<_> = images
        .into_iter()
        .filter(|image| bundle_identity(&image.bundle).as_ref() == Some(&identity))
        .collect();

    if images.len() != 1 {
        return Ok(true);
    }
    let installer = &images[0];
    let key = completion_key(installer, &identity);
    let history_path =
        home.join("Library/Application Support/io.hstudio.desktop/installer-completion.json");
    let mut history = read_history(&history_path);
    if history.images.contains(&key) {
        return Ok(true);
    }
    let choice = cleanup_choice(&native_dialog(
        "hStudio is installed",
        "The installer disk is still open. You can eject it and move the downloaded disk image to Trash.",
        &["Keep", "Eject", "Eject and Move to Trash"],
    )?);
    // Keep is an explicit choice, not a reason to ask on every app launch.
    // If recording it fails, skip cleanup rather than repeatedly prompting.
    history.images.insert(key);
    if history.images.len() > 128 {
        history.images = history.images.into_iter().rev().take(128).collect();
    }
    write_history(&history_path, &history)?;
    if choice == CleanupChoice::Keep {
        return Ok(true);
    }
    if let Err(error) = complete_installation(installer, &identity, choice) {
        // Keep the app usable and the original file intact on a busy disk or
        // failed permission check. Never force-eject or permanently delete it.
        let _ = native_dialog("Installer cleanup could not finish", &format!("{error}\n\nYou can eject the installer disk and move its disk image to Trash in Finder."), &["OK"]);
    }
    Ok(true)
}

fn requires_installation(bundle: &Path, home: &Path, read_only: bool) -> bool {
    read_only && !is_installed_location(bundle, home)
}

fn read_only_filesystem(path: &Path) -> Option<bool> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut filesystem: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &mut filesystem) } != 0 {
        return None;
    }
    Some(filesystem.f_flags & libc::MNT_RDONLY as u32 != 0)
}

fn bundle_containing_executable(executable: &Path) -> Option<PathBuf> {
    let executable = fs::canonicalize(executable).ok()?;
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then(|| bundle.to_path_buf())
}

fn user_home() -> Option<PathBuf> {
    // Do not use HOME from a launch environment to choose what may be cleaned up.
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 * 1024];
    let error = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut record,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut result,
        )
    };
    if error != 0 || result.is_null() || record.pw_dir.is_null() {
        return None;
    }
    let path = unsafe { std::ffi::CStr::from_ptr(record.pw_dir) }
        .to_str()
        .ok()?;
    Some(PathBuf::from(path))
}

fn is_installed_location(bundle: &Path, home: &Path) -> bool {
    bundle.parent().is_some_and(|parent| {
        parent == Path::new("/Applications") || parent == home.join("Applications")
    })
}

fn bundle_identity(bundle: &Path) -> Option<BundleIdentity> {
    let metadata = fs::symlink_metadata(bundle).ok()?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return None;
    }
    let contents = bundle.join("Contents");
    let info_path = contents.join("Info.plist");
    let info_bytes = read_regular_file(&info_path, 256 * 1024).ok()?;
    let info = parse_plist(&info_bytes).ok()?;
    let identifier = info["CFBundleIdentifier"].as_str()?.to_owned();
    if identifier != BUNDLE_ID || info["CFBundlePackageType"] != "APPL" {
        return None;
    }
    let executable = info["CFBundleExecutable"].as_str()?.to_owned();
    if executable.is_empty()
        || Path::new(&executable).components().count() != 1
        || !matches!(
            Path::new(&executable).components().next(),
            Some(std::path::Component::Normal(_))
        )
    {
        return None;
    }
    let identity = BundleIdentity {
        identifier,
        version: info["CFBundleShortVersionString"].as_str()?.to_owned(),
        build: info["CFBundleVersion"].as_str()?.to_owned(),
        executable_hash: file_hash(&contents.join("MacOS").join(&executable)).ok()?,
        seal_hash: file_hash(&contents.join("_CodeSignature/CodeResources")).ok()?,
        info_hash: format!("{:x}", Sha256::digest(&info_bytes)),
        executable,
    };
    let verification = capture(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(bundle),
        Duration::from_secs(30),
    )
    .ok()?;
    verification.0.then_some(identity)
}

fn file_hash(path: &Path) -> Result<String, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > 1024 * 1024 * 1024
    {
        return Err("The installer contains an unexpected application file".into());
    }
    let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn image_file(path: &Path) -> Option<ImageFile> {
    if !path.is_absolute() || !path.extension()?.to_str()?.eq_ignore_ascii_case("dmg") {
        return None;
    }
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.uid() != unsafe { libc::getuid() }
    {
        return None;
    }
    Some(ImageFile {
        path: fs::canonicalize(path).ok()?,
        device: metadata.dev(),
        inode: metadata.ino(),
        size: metadata.len(),
        modified: metadata.mtime(),
        modified_ns: metadata.mtime_nsec(),
    })
}

fn valid_device(value: &str) -> bool {
    value.strip_prefix("/dev/disk").is_some_and(|suffix| {
        let mut parts = suffix.split('s');
        parts.all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn parse_images(value: &Value) -> Vec<MountedInstaller> {
    let mut images = Vec::new();
    for entry in value["images"].as_array().into_iter().flatten() {
        if entry["writeable"] != false || entry["image-encrypted"] == true {
            continue;
        }
        if entry["owner-uid"]
            .as_u64()
            .is_some_and(|uid| uid != u64::from(unsafe { libc::getuid() }))
        {
            continue;
        }
        let Some(image) = entry["image-path"]
            .as_str()
            .and_then(|path| image_file(Path::new(path)))
        else {
            continue;
        };
        for entity in entry["system-entities"].as_array().into_iter().flatten() {
            let Some(mount) = entity["mount-point"].as_str().map(PathBuf::from) else {
                continue;
            };
            let Some(device) = entity["dev-entry"]
                .as_str()
                .filter(|value| valid_device(value))
            else {
                continue;
            };
            if mount.parent() != Some(Path::new("/Volumes")) || !mount.is_dir() {
                continue;
            }
            let Ok(mount) = fs::canonicalize(mount) else {
                continue;
            };
            let bundle = mount.join("hStudio.app");
            if !installer_layout(&mount) {
                continue;
            }
            images.push(MountedInstaller {
                image: image.clone(),
                mount,
                device: device.to_owned(),
                bundle,
            });
        }
    }
    images
}

fn installer_layout(mount: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(mount.join("hStudio.app")) else {
        return false;
    };
    if !metadata.is_dir()
        || metadata.file_type().is_symlink()
        || fs::read_link(mount.join("Applications")).ok().as_deref()
            != Some(Path::new("/Applications"))
    {
        return false;
    }
    // Do not propose cleanup of a backup/shared DMG containing other documents.
    let Ok(mut entries) = fs::read_dir(mount) else {
        return false;
    };
    entries.all(|entry| {
        entry.ok().is_some_and(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.starts_with('.') || matches!(name, "hStudio.app" | "Applications")
            })
        })
    })
}

fn mounted_installers(identity: &BundleIdentity) -> Result<Vec<MountedInstaller>, String> {
    Ok(mounted_images()?
        .into_iter()
        .filter(|image| bundle_identity(&image.bundle).as_ref() == Some(identity))
        .collect())
}

fn mounted_images() -> Result<Vec<MountedInstaller>, String> {
    let (success, bytes) = capture(
        Command::new("/usr/bin/hdiutil").args(["info", "-plist"]),
        Duration::from_secs(10),
    )?;
    if !success {
        return Err("Could not inspect mounted installer disks".into());
    }
    Ok(parse_images(&parse_plist(&bytes)?))
}

fn parse_plist(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_CAPTURE {
        return Err("The installer disk information is too large".into());
    }
    // hdiutil may return plist Data/Date values; plutil's JSON conversion rejects
    // those. Parse the original plist, including binary Info.plist files.
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn completion_key(installer: &MountedInstaller, identity: &BundleIdentity) -> String {
    let content = format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        installer.image.path.display(),
        installer.image.device,
        installer.image.inode,
        installer.image.size,
        installer.image.modified,
        installer.image.modified_ns,
        identity.version,
        identity.build,
        identity.seal_hash
    );
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn read_history(path: &Path) -> CompletionHistory {
    private_file_bytes(path, 64 * 1024)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn private_file_bytes(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return None;
    };
    if metadata.uid() != unsafe { libc::getuid() } {
        return None;
    }
    read_regular_file(path, limit).ok()
}

fn write_history(path: &Path, history: &CompletionHistory) -> Result<(), String> {
    write_private_json(path, history)
}

fn read_regular_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit as u64 {
        return Err("Unexpected installer file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|error| error.to_string())?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err("The installer file is too large".into());
    }
    Ok(bytes)
}

fn write_private_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let directory = path
        .parent()
        .ok_or("The installer preferences folder is unavailable")?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(format!(".installer-completion-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        file.write_all(&serde_json::to_vec(value).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&temporary, path).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn cleanup_choice(button: &str) -> CleanupChoice {
    match button {
        "Eject" => CleanupChoice::Eject,
        "Eject and Move to Trash" => CleanupChoice::EjectAndTrash,
        _ => CleanupChoice::Keep,
    }
}

fn complete_installation(
    installer: &MountedInstaller,
    identity: &BundleIdentity,
    choice: CleanupChoice,
) -> Result<(), String> {
    if choice == CleanupChoice::Keep {
        return Ok(());
    }
    if !mounted_installers(identity)?.contains(installer) {
        return Err("The installer disk has changed. No files were removed.".into());
    }
    let (success, _) = capture(
        Command::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(&installer.device),
        Duration::from_secs(30),
    )?;
    if !success {
        return Err("The installer disk is still in use and could not be ejected.".into());
    }
    // Do not move a file which was replaced while the confirmation was open.
    if choice == CleanupChoice::EjectAndTrash {
        if image_file(&installer.image.path).as_ref() != Some(&installer.image) {
            return Err("The downloaded disk image has changed. It was not moved to Trash.".into());
        }
        trash_item(&installer.image.path)?;
    }
    Ok(())
}

const DIALOG_SCRIPT: &str = r#"function run(argv) {
  const app = Application.currentApplication();
  app.includeStandardAdditions = true;
  try {
    const result = app.displayDialog(argv[1], {withTitle: argv[0], buttons: argv.slice(2), defaultButton: argv[argv.length - 1], cancelButton: argv[2]});
    return result.buttonReturned;
  } catch (error) {
    if (error.errorNumber === -128) return argv[2];
    throw error;
  }
}"#;

fn native_dialog(title: &str, message: &str, buttons: &[&str]) -> Result<String, String> {
    let output = Command::new("/usr/bin/osascript")
        .args([
            "-l",
            "JavaScript",
            "-e",
            DIALOG_SCRIPT,
            "--",
            title,
            message,
        ])
        .args(buttons)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("The installer dialog could not be opened".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// Foundation's Trash API does not ask for Apple Events access to control Finder,
// and unlike unlink/removeItem it retains the user's ability to recover the DMG.
const TRASH_SCRIPT: &str = r#"ObjC.import('Foundation');
function run(argv) {
  const url = $.NSURL.fileURLWithPath(argv[0]);
  if (!$.NSFileManager.defaultManager.trashItemAtURLResultingItemURLError(url, null, null)) {
    throw Error('Could not move the disk image to Trash');
  }
  return true;
}"#;

fn trash_item(path: &Path) -> Result<(), String> {
    let (success, bytes) = capture(
        Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", TRASH_SCRIPT, "--"])
            .arg(path),
        Duration::from_secs(30),
    )?;
    if !success || String::from_utf8_lossy(&bytes).trim() != "true" {
        return Err("The disk was ejected, but its disk image could not be moved to Trash.".into());
    }
    Ok(())
}

fn capture(command: &mut Command, timeout: Duration) -> Result<(bool, Vec<u8>), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("The installer command has no output channel")?;
    let flags = unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err("The installer command output could not be opened".into());
    }
    let mut bytes = Vec::new();
    let started = Instant::now();
    let result = loop {
        if let Err(error) = drain_output(&mut stdout, &mut bytes) {
            break Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // Drain bytes already written, but never wait for a helper which
                // might still hold a duplicate pipe after hdiutil has exited.
                break drain_output(&mut stdout, &mut bytes).map(|_| (status.success(), bytes));
            }
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Ok(None) => break Err("The installer command timed out".to_owned()),
            Err(error) => break Err(error.to_string()),
        }
    };
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn drain_output(stdout: &mut impl Read, bytes: &mut Vec<u8>) -> Result<(), String> {
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) if bytes.len() + count <= MAX_CAPTURE => {
                bytes.extend_from_slice(&buffer[..count])
            }
            Ok(_) => return Err("The installer command returned too much data".into()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn startup_excludes_updater_source_headless_and_login_launches() {
        assert!(skip_installation(true, &[]));
        assert!(skip_installation(false, &["--headless".into()]));
        assert!(skip_installation(false, &["--autostart".into()]));
        assert!(!skip_installation(false, &[]));
    }

    #[test]
    fn installed_bundle_and_device_paths_are_restricted() {
        let home = Path::new("/Users/test");
        assert!(is_installed_location(
            Path::new("/Applications/hStudio.app"),
            home
        ));
        assert!(is_installed_location(
            Path::new("/Users/test/Applications/hStudio.app"),
            home
        ));
        assert!(!is_installed_location(
            Path::new("/Users/test/Downloads/hStudio.app"),
            home
        ));
        assert!(!is_installed_location(
            Path::new("/Volumes/hStudio/hStudio.app"),
            home
        ));
        assert!(valid_device("/dev/disk7"));
        assert!(valid_device("/dev/disk7s1s1"));
        for path in [
            "/dev/disk",
            "/dev/disk7;rm",
            "/dev/disk7s",
            "/tmp/disk7",
            "/dev/disk7/../disk1",
        ] {
            assert!(!valid_device(path));
        }
        assert_eq!(cleanup_choice("cancel"), CleanupChoice::Keep);
        assert!(requires_installation(
            Path::new("/private/var/randomized/hStudio.app"),
            home,
            true
        ));
        assert!(requires_installation(
            Path::new("/Volumes/hStudio/hStudio.app"),
            home,
            true
        ));
        assert!(!requires_installation(
            Path::new("/Applications/hStudio.app"),
            home,
            true
        ));
        assert!(!requires_installation(
            Path::new("/Users/test/Applications/hStudio.app"),
            home,
            true
        ));
        assert!(!requires_installation(
            Path::new("/source/target/release/bundle/macos/hStudio.app"),
            home,
            false
        ));
    }

    #[test]
    fn history_remembers_keep_without_rewriting_other_settings() {
        let root = std::env::temp_dir().join(format!(
            "hstudio-installer-history-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join("installer-completion.json");
        let mut history = CompletionHistory::default();
        history.images.insert("test-image".into());
        write_history(&path, &history).unwrap();
        assert!(read_history(&path).images.contains("test-image"));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn updater_receipt_is_consumed_once_by_the_matching_bundle_and_expires() {
        let root =
            std::env::temp_dir().join(format!("hstudio-installer-update-{}", uuid::Uuid::new_v4()));
        let path = root.join("installer-update-restart.json");
        let bundle = Path::new("/Applications/hStudio.app");
        let receipt = UpdateRestart {
            bundle: bundle.to_owned(),
            issued: 1000,
        };
        write_private_json(&path, &receipt).unwrap();
        assert!(!consume_update_restart_at(
            &path,
            Some(Path::new("/Volumes/hStudio/hStudio.app")),
            Some(1001)
        ));
        assert!(path.is_file());
        assert!(consume_update_restart_at(&path, Some(bundle), Some(1001)));
        assert!(!path.exists());
        assert!(!consume_update_restart_at(&path, Some(bundle), Some(1002)));
        write_private_json(&path, &receipt).unwrap();
        assert!(!consume_update_restart_at(&path, Some(bundle), Some(1601)));
        assert!(!path.exists());
        write_private_json(&path, &receipt).unwrap();
        assert!(!consume_update_restart_at(&path, Some(bundle), Some(999)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn image_parser_rejects_writable_foreign_and_non_disk_images() {
        let value = serde_json::json!({"images": [
            {"image-path":"/tmp/not-an-installer.iso", "writeable":false, "system-entities":[{"dev-entry":"/dev/disk9", "mount-point":"/Volumes/Fake"}]},
            {"image-path":"/tmp/installer.dmg", "writeable":true, "system-entities":[{"dev-entry":"/dev/disk9", "mount-point":"/Volumes/Fake"}]},
            {"image-path":"/tmp/installer.dmg", "writeable":false, "owner-uid": unsafe {libc::getuid()} + 1, "system-entities":[{"dev-entry":"/dev/disk9", "mount-point":"/Volumes/Fake"}]}
        ]});
        assert!(parse_images(&value).is_empty());
        assert!(parse_plist(b"not a plist").is_err());
        let value = parse_plist(br#"<?xml version="1.0"?><plist version="1.0"><dict><key>images</key><array/><key>extraData</key><data>YWJj</data><key>extraDate</key><date>2026-11-08T10:00:00Z</date></dict></plist>"#).unwrap();
        assert_eq!(value["images"], serde_json::json!([]));
    }

    struct NativeFixture {
        root: PathBuf,
        image: PathBuf,
        trashed: Option<PathBuf>,
    }

    impl Drop for NativeFixture {
        fn drop(&mut self) {
            if let Ok((true, bytes)) = capture(
                Command::new("/usr/bin/hdiutil").args(["info", "-plist"]),
                Duration::from_secs(10),
            ) {
                if let Ok(value) = parse_plist(&bytes) {
                    for installer in parse_images(&value) {
                        if installer.image.path == self.image {
                            let _ = capture(
                                Command::new("/usr/bin/hdiutil")
                                    .arg("detach")
                                    .arg(installer.device),
                                Duration::from_secs(30),
                            );
                        }
                    }
                }
            }
            if let Some(path) = &self.trashed {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Explicit native smoke test: creates its own signed dummy app and DMG,
    /// ejects only that test disk and moves only its generated DMG to Trash.
    #[test]
    #[ignore = "creates and mounts an isolated macOS test disk image"]
    fn native_verified_dmg_eject_and_trash() {
        let root =
            std::env::temp_dir().join(format!("hstudio-installer-native-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let image = root.join(format!(
            "hstudio-installer-test '{}.dmg",
            uuid::Uuid::new_v4()
        ));
        let mut fixture = NativeFixture {
            root: root.clone(),
            image: image.clone(),
            trashed: None,
        };
        fs::create_dir_all(root.join("source/hStudio.app/Contents/MacOS")).unwrap();
        let app = root.join("source/hStudio.app");
        std::os::unix::fs::symlink("/Applications", root.join("source/Applications")).unwrap();
        fs::copy("/usr/bin/true", app.join("Contents/MacOS/h-studio")).unwrap();
        fs::write(app.join("Contents/Info.plist"), r#"<?xml version="1.0"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.hstudio.desktop</string><key>CFBundleExecutable</key><string>h-studio</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleShortVersionString</key><string>0.0.installer-test</string><key>CFBundleVersion</key><string>0</string></dict></plist>"#).unwrap();
        assert!(Command::new("/usr/bin/codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&app)
            .status()
            .unwrap()
            .success());
        let identity = bundle_identity(&app).unwrap();
        let volume = format!("hStudio test {}", uuid::Uuid::new_v4());
        assert!(
            capture(
                Command::new("/usr/bin/hdiutil")
                    .args([
                        "create",
                        "-quiet",
                        "-format",
                        "UDZO",
                        "-fs",
                        "HFS+",
                        "-volname",
                        &volume,
                        "-srcfolder"
                    ])
                    .arg(root.join("source"))
                    .arg(&image),
                Duration::from_secs(60)
            )
            .unwrap()
            .0
        );
        assert!(
            capture(
                Command::new("/usr/bin/hdiutil")
                    .args(["attach", "-readonly", "-nobrowse", "-noautoopen"])
                    .arg(&image),
                Duration::from_secs(30)
            )
            .unwrap()
            .0
        );
        let installers = mounted_installers(&identity).unwrap();
        let installer = installers
            .into_iter()
            .find(|candidate| candidate.image.path == image)
            .expect("the signed test installer is recognized");
        let mount = installer.mount.clone();
        assert_eq!(read_only_filesystem(&installer.bundle), Some(true));
        assert_eq!(read_only_filesystem(&app), Some(false));
        assert_eq!(bundle_identity(&installer.bundle), Some(identity.clone()));
        let mut changed_identity = identity.clone();
        changed_identity.version.push_str("-different");
        assert!(!mounted_installers(&changed_identity)
            .unwrap()
            .contains(&installer));
        complete_installation(&installer, &identity, CleanupChoice::Eject).unwrap();
        assert!(!mount.exists());
        assert!(image.is_file());
        assert!(
            capture(
                Command::new("/usr/bin/hdiutil")
                    .args(["attach", "-readonly", "-nobrowse", "-noautoopen"])
                    .arg(&image),
                Duration::from_secs(30)
            )
            .unwrap()
            .0
        );
        let installer = mounted_installers(&identity)
            .unwrap()
            .into_iter()
            .find(|candidate| candidate.image.path == image)
            .unwrap();
        // Avoid the NSURL** output pointer: its JXA bridge crashes on some
        // macOS versions. A unique test basename cannot collide in Trash.
        let (_, directory) = capture(Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", "ObjC.import('Foundation'); function run(argv) { return ObjC.unwrap($.NSFileManager.defaultManager.URLForDirectoryInDomainAppropriateForURLCreateError(102,1,$.NSURL.fileURLWithPath(argv[0]),false,null).path); }", "--"]).arg(&image), Duration::from_secs(10)).unwrap();
        let trashed = PathBuf::from(String::from_utf8_lossy(&directory).trim())
            .join(image.file_name().unwrap());
        fixture.trashed = Some(trashed.clone());
        complete_installation(&installer, &identity, CleanupChoice::EjectAndTrash).unwrap();
        assert!(!mount.exists());
        assert!(!image.exists());
        assert!(trashed.is_file());
        assert_eq!(trashed.file_name(), image.file_name());
        // Remove only this generated test artifact, never another Trash item.
        fs::remove_file(trashed).unwrap();
        fixture.trashed = None;
    }
}
