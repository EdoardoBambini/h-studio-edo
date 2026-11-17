//! Evidence-based startup and resource checks. Inspection never changes disk
//! encryption, mounts, credentials or service permissions.
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io::Read, path::Path};

#[cfg(target_os = "linux")]
const LINUX_ENCRYPTION: &str =
    "https://documentation.ubuntu.com/security/security-features/storage/encryption-file/";
#[cfg(windows)]
const WINDOWS_EFS: &str = "https://learn.microsoft.com/windows/win32/fileio/file-encryption";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BootScope {
    Startup,
    Models,
    Projects,
    Storage,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BootActionKind {
    Settings,
    Guide,
    Repair,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BootAction {
    pub kind: BootActionKind,
    pub label: String,
    pub url: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BootIssue {
    pub id: String,
    pub title: String,
    pub message: String,
    pub scope: BootScope,
    /// A present access failure. Encryption enabled on an unlocked volume is
    /// only a startup limitation, never a reason to disable a working chat.
    pub blocks_now: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<BootAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide_url: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootDiagnostics {
    pub host_name: String,
    pub issues: Vec<BootIssue>,
}
fn host_name() -> String {
    sysinfo::System::host_name()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this computer".into())
}
#[cfg(any(target_os = "linux", windows))]
fn guide(url: &str) -> BootAction {
    BootAction {
        kind: BootActionKind::Guide,
        label: "Read setup guide".into(),
        url: url.into(),
    }
}
fn inaccessible(
    id: String,
    scope: BootScope,
    path: &Path,
    host: &str,
    error: &std::io::Error,
    startup: bool,
) -> BootIssue {
    let purpose = match scope {
        BootScope::Storage => "open and save your chats",
        BootScope::Models => "load this model",
        BootScope::Projects => "work with this project",
        BootScope::Startup => "start the provider",
    };
    let (title, default_remedy) = match scope {
        BootScope::Storage => (
            "Chat storage is unavailable",
            "Unlock its disk and restore read/write access to hStudio's data folder",
        ),
        BootScope::Models => (
            "A model file is unavailable",
            "Unlock or mount its disk, or choose an accessible model file in Models",
        ),
        BootScope::Projects => (
            "A project folder is unavailable",
            "Unlock or mount its disk and grant access to the selected project",
        ),
        BootScope::Startup => (
            "Provider files are unavailable",
            "Unlock or mount their disk and restore access to the provider files",
        ),
    };
    let remedy = match error.kind() {
        std::io::ErrorKind::PermissionDenied => {
            "Restore access permissions for hStudio and its provider service"
        }
        std::io::ErrorKind::StorageFull => "Free disk space so hStudio can save chat data",
        std::io::ErrorKind::ReadOnlyFilesystem => {
            "Use a writable volume for chat data and projects"
        }
        _ => default_remedy,
    };
    let startup_remedy = match error.kind() {
        std::io::ErrorKind::PermissionDenied => "grant the provider service access to the file or folder shown below",
        std::io::ErrorKind::StorageFull => "free space on the disk containing this resource",
        std::io::ErrorKind::ReadOnlyFilesystem => "move the affected data to a writable disk",
        std::io::ErrorKind::NotFound => "restore the file or folder shown below, or choose an available location",
        _ => "make the file or folder shown below accessible to the provider service",
    };
    let guide_url = (error.kind() == std::io::ErrorKind::PermissionDenied).then(|| {
        if cfg!(target_os = "macos") {
            "https://support.apple.com/guide/mac-help/mchlp1203/mac"
        } else if cfg!(windows) {
            "https://learn.microsoft.com/windows/win32/fileio/file-security-and-access-rights"
        } else {
            "https://help.ubuntu.com/stable/ubuntu-help/nautilus-file-properties-permissions.html"
        }
        .to_string()
    });
    #[allow(unused_mut)]
    let mut issue = BootIssue {
        id,
        title: title.into(),
        message: if startup {
            format!("To let \"Provider before login\" {purpose}, {startup_remedy}. The service cannot access this resource: {error}.")
        } else {
            format!(
                "{} cannot access {}: {}. {} on {}.",
                host,
                path.display(),
                error,
                remedy,
                host
            )
        },
        scope,
        blocks_now: true,
        resource_path: Some(path.display().to_string()),
        action: None,
        guide_url,
    };
    #[cfg(target_os = "linux")]
    if error.raw_os_error() == Some(libc::ENOKEY) {
        issue.title = "An encryption key is unavailable".into();
        issue.message = if startup {
            format!("To let \"Provider before login\" {purpose}, unlock the encrypted location containing this resource and allow background services to use its encryption key. Unlocking it for the desktop session alone does not always make the key available to the service.")
        } else {
            format!("{} cannot read {} because its filesystem encryption key is unavailable. Unlock this volume or sign in to activate its encrypted home folder on {}. If it is already unlocked, review the encryption policy's access to background services.", host, path.display(), host)
        };
        issue.guide_url = Some(
            "https://github.com/google/fscrypt#some-processes-cant-access-unlocked-encrypted-files"
                .into(),
        );
    }
    #[cfg(windows)]
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        use std::os::windows::fs::MetadataExt;
        if fs::metadata(path).is_ok_and(|metadata| metadata.file_attributes() & 0x4000 != 0) {
            issue.title = "An encrypted resource is unavailable".into();
            issue.message = if startup {
                format!("To let \"Provider before login\" {purpose}, move this resource to an unencrypted folder or turn off EFS for it in File Explorer → Properties → Advanced. Windows passwordless background logon cannot decrypt EFS-protected files.")
            } else {
                format!("{} cannot access the EFS-encrypted resource {} from Windows passwordless background logon. Move this resource to an unencrypted folder, or decrypt only this resource in File Explorer → Properties → Advanced on {}.", host, path.display(), host)
            };
            issue.guide_url = Some(WINDOWS_EFS.into());
        }
    }
    issue
}
fn readable_file(path: &Path) -> std::io::Result<()> {
    let mut file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("The path is not a file"));
    }
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte)
}
fn existing_storage_parent(path: &Path) -> std::io::Result<std::path::PathBuf> {
    for candidate in path.ancestors() {
        match fs::metadata(candidate) {
            Ok(_) => return Ok(candidate.to_path_buf()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            // A locked or inaccessible directory is not an absent directory.
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "No existing storage directory",
    ))
}
/// Checks the same filesystem identity as the caller, without running system
/// commands. Call inside the service for service access, never infer its access
/// from a successful check performed by the desktop account.
/// `selected_profile=None` checks all enabled models (Settings); an alias checks
/// just that profile (remote chat). An empty alias checks chat storage only.
pub fn current_access(
    data_dir: &Path,
    settings: &Settings,
    selected_profile: Option<&str>,
    project_paths: Vec<String>,
) -> BootDiagnostics {
    resource_access(data_dir, settings, selected_profile, project_paths, false)
}

pub fn startup_access(
    data_dir: &Path,
    settings: &Settings,
    project_paths: Vec<String>,
) -> BootDiagnostics {
    resource_access(data_dir, settings, None, project_paths, true)
}

fn resource_access(
    data_dir: &Path,
    settings: &Settings,
    selected_profile: Option<&str>,
    project_paths: Vec<String>,
    startup: bool,
) -> BootDiagnostics {
    let host = host_name();
    let mut issues = vec![];
    let mut checked_storage = HashSet::new();
    for directory in [
        data_dir.to_path_buf(),
        data_dir.join("agent"),
        data_dir.join("agent/sessions"),
        data_dir.join("agent/connections"),
        data_dir.join("agent/remote-chat"),
    ] {
        // Fresh installations may not have all subfolders yet. Check the
        // nearest existing parent where the normal store would create them.
        let target = if directory == data_dir {
            directory.clone()
        } else {
            match existing_storage_parent(&directory) {
                Ok(target) => target,
                Err(error) => {
                    issues.push(inaccessible(
                        format!("chat-storage-{}", issues.len()),
                        BootScope::Storage,
                        &directory,
                        &host,
                        &error,
                        startup,
                    ));
                    continue;
                }
            }
        };
        if !checked_storage.insert(target.clone()) {
            continue;
        }
        if let Err(error) = writable_directory(&target) {
            issues.push(inaccessible(
                format!("chat-storage-{}", issues.len()),
                BootScope::Storage,
                &target,
                &host,
                &error,
                startup,
            ));
        }
    }
    for file in [
        data_dir.join("settings.json"),
        data_dir.join("agent/connections/models.json"),
        data_dir.join("agent/remote-chat/devices.json"),
    ] {
        let result = match fs::metadata(&file) {
            Ok(_) => readable_file(&file),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            issues.push(inaccessible(
                format!("chat-store-file-{}", issues.len()),
                BootScope::Storage,
                &file,
                &host,
                &error,
                startup,
            ));
        }
    }
    let mut seen = HashSet::new();
    for profile in settings
        .effective_profiles()
        .into_iter()
        .filter(|p| crate::model_configurations::discovery_available(settings, p) && selected_profile.is_none_or(|alias| alias == p.api_alias))
    {
        for path in profile.required_files() {
            if !seen.insert(path.to_owned()) {
                continue;
            }
            if let Err(error) = readable_file(Path::new(path)) {
                issues.push(inaccessible(
                    format!("model-unavailable-{}", issues.len()),
                    BootScope::Models,
                    Path::new(path),
                    &host,
                    &error,
                    startup,
                ));
            }
        }
    }
    for path in crate::downloads::images::profile_resource_paths(settings, selected_profile) {
        if !seen.insert(path.to_string_lossy().into_owned()) { continue; }
        if let Err(error) = readable_file(&path) {
            issues.push(inaccessible(
                format!("model-unavailable-{}", issues.len()), BootScope::Models,
                &path, &host, &error, startup,
            ));
        }
    }
    for path in project_paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Err(error) = fs::read_dir(&path) {
            issues.push(inaccessible(
                format!("project-unavailable-{}", issues.len()),
                BootScope::Projects,
                Path::new(&path),
                &host,
                &error,
                startup,
            ));
        }
    }
    BootDiagnostics {
        host_name: host,
        issues,
    }
}

fn writable_directory(path: &Path) -> std::io::Result<()> {
    fs::read_dir(path)?;
    let probe = path.join(format!(".access-check-{}", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&probe)?;
    drop(file);
    fs::remove_file(probe)
}

/// Enumerate saved project references without creating an AgentManager or
/// rewriting sessions. Stop as soon as the top-level project field is decoded;
/// conversation history does not need to be read for service setup.
pub fn configured_project_directories(data: &Path) -> Vec<String> {
    use serde::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};
    struct ProjectField<'a>(&'a mut Option<String>);
    impl<'de> Visitor<'de> for ProjectField<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a saved chat session")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(key) = map.next_key::<String>()? {
                if key == "projectDirectory" {
                    *self.0 = Some(map.next_value::<String>()?);
                    // Intentionally stop before reading the potentially large
                    // messages field. Only the decoded project is returned.
                    return Err(serde::de::Error::custom("project reference read"));
                }
                map.next_value::<IgnoredAny>()?;
            }
            Ok(())
        }
    }
    let mut projects = HashSet::new();
    // Named projects can contain several folders, including projects with no
    // chats yet. Read their small registry without instantiating the agent or
    // loading any conversation payload.
    let registry = data.join("agent/projects.json");
    if fs::symlink_metadata(&registry).is_ok_and(|metadata| metadata.is_file()
        && !metadata.file_type().is_symlink() && metadata.len() <= 2 * 1024 * 1024) {
        if let Ok(bytes) = fs::read(&registry) {
            if let Ok(saved) = serde_json::from_slice::<Vec<crate::agent::AgentProject>>(&bytes) {
                for project in saved.into_iter().take(256) {
                    for path in project.directories.into_iter().take(16) {
                        if Path::new(&path).is_absolute() && !path.contains(['\n', '\r', '\0']) { projects.insert(path); }
                    }
                }
            }
        }
    }
    let Ok(entries) = fs::read_dir(data.join("agent/sessions")) else {
        let mut values = projects.into_iter().collect::<Vec<_>>(); values.sort(); return values;
    };
    for entry in entries.take(4096).filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        if !fs::symlink_metadata(&path)
            .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink() && m.len() <= 8 * 1024 * 1024)
        {
            continue;
        }
        let Ok(file) = fs::File::open(path) else {
            continue;
        };
        let mut project = None;
        let mut parser = serde_json::Deserializer::from_reader(file.take(64 * 1024));
        let _ = parser.deserialize_map(ProjectField(&mut project));
        if let Some(project) =
            project.filter(|p| Path::new(p).is_absolute() && !p.contains(['\n', '\r', '\0']))
        {
            projects.insert(project);
        }
        if projects.len() >= 512 {
            break;
        }
    }
    let mut projects = projects.into_iter().collect::<Vec<_>>();
    projects.sort();
    projects
}

#[cfg(not(windows))]
async fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).env("LC_ALL", "C").kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// System encryption checks are requested on settings/connection inspection,
/// not in each stream/status poll. No administrator authorization is requested.
pub async fn inspect(
    data_dir: &Path,
    settings: &Settings,
    project_paths: Vec<String>,
) -> BootDiagnostics {
    let mut report = current_access(data_dir, settings, None, project_paths.clone());
    #[cfg(target_os = "macos")]
    if let Some(status) = output("/usr/bin/fdesetup", &["status"]).await {
        if filevault_requires_unlock(&status) {
            report.issues.push(BootIssue {
                id: "filevault-startup-unlock".into(), title: "FileVault requires an initial unlock".into(),
                message: "To use \"Provider before login\" without entering your password after a restart, turn off FileVault on this Mac. This allows hStudio to expose models and enable Chat sharing before you sign in, but reduces protection for data stored on your Mac.".into(),
                scope: BootScope::Startup, blocks_now: false, resource_path: None,
                action: Some(BootAction { kind: BootActionKind::Settings, label: "Open FileVault settings".into(), url: "x-apple.systempreferences:com.apple.preference.security?FileVault".into() }),
                guide_url: Some("https://support.apple.com/guide/mac-help/mchlp2560/mac".into()),
            });
        }
    }
    #[cfg(target_os = "linux")]
    linux_inspect(data_dir, settings, &project_paths, &mut report).await;
    #[cfg(windows)]
    windows_inspect(data_dir, settings, &project_paths, &mut report);
    report
}

#[cfg(any(target_os = "macos", test))]
fn filevault_requires_unlock(status: &str) -> bool {
    let status = status.to_ascii_lowercase();
    status.contains("filevault is on")
        || status.contains("encryption in progress")
        || status.contains("decryption in progress")
}

#[cfg(target_os = "linux")]
async fn linux_inspect(
    data: &Path,
    settings: &Settings,
    projects: &[String],
    report: &mut BootDiagnostics,
) {
    let home = std::env::var("HOME")
        .ok()
        .filter(|value| value.starts_with('/'));
    let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    if let Some(home) = home.as_deref() {
        let pam = fs::read_dir("/etc/pam.d")
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| fs::read_to_string(entry.path()).ok())
            .collect::<Vec<_>>()
            .join("\n");
        let encrypted_home = home_encryption(
            home,
            &mounts,
            &pam,
            fs::read_to_string(Path::new(home).join(".ecryptfs/Private.mnt"))
                .is_ok_and(|mount| mount.trim() == home),
        );
        let user = std::env::var("USER").unwrap_or_default();
        let homed = if !user.is_empty() {
            output("homectl", &["inspect", &user, "--json=short"])
                .await
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        } else {
            None
        };
        let homed_storage = homed
            .as_ref()
            .and_then(|v| v.get("storage"))
            .and_then(|v| v.as_str());
        let fscrypt = if active_pam(&pam, "pam_fscrypt.so") {
            output("fscrypt", &["status", home]).await
        } else {
            None
        };
        let fscrypt_login = fscrypt.as_deref().is_some_and(|s| {
            s.contains("Policy:")
                && s.contains("Unlocked:")
                && s.contains(&format!("login protector for {user}"))
        });
        if encrypted_home
            || homed_storage
                .is_some_and(|v| matches!(v, "luks" | "fscrypt" | "directory" | "subvolume"))
            || fscrypt_login
        {
            report.issues.push(BootIssue {
                id: "linux-login-home".into(), title: "The home folder is activated at login".into(),
                message: "To let \"Provider before login\" access your models, chats and projects, store its required files in a location available before you sign in, or configure your home folder to unlock at startup. This home folder is activated at login, so files stored inside it may be unavailable to the background service.".into(),
                scope: BootScope::Startup, blocks_now: false, resource_path: Some(home.into()),
                action: Some(guide(if homed_storage.is_some() { "https://freedesktop.org/software/systemd/man/latest/pam_systemd_home.html" } else if fscrypt_login { "https://github.com/google/fscrypt#pam-module" } else { LINUX_ENCRYPTION })),
                guide_url: None,
            });
        }
    }
    // Only matching, active crypttab mappings with an interactive key source
    // produce a boot-unlock notice. A random encrypted disk attached elsewhere
    // is not a limitation of this provider.
    let crypttab = fs::read_to_string("/etc/crypttab").unwrap_or_default();
    let mut paths = vec![data.to_path_buf()];
    paths.extend(
        settings
            .effective_profiles()
            .into_iter()
            .filter(|p| crate::model_configurations::discovery_available(settings, p))
            .flat_map(|p| p.required_files().map(std::path::PathBuf::from).collect::<Vec<_>>()),
    );
    paths.extend(crate::downloads::images::profile_resource_paths(settings, None));
    paths.extend(settings.model_directories.iter().map(Into::into));
    paths.extend(projects.iter().map(Into::into));
    if settings.runner_before_login {
        linux_mount_dependencies(&mounts, &paths, report).await;
    }
    let mut sources = HashSet::new();
    for path in paths {
        let path = resource_location(&path);
        if let Some(source) = mounted_source(&mounts, &path) {
            if source.starts_with("/dev/") {
                sources.insert(source);
            }
        }
    }
    let mut mappings = HashSet::new();
    let mut formats = std::collections::HashMap::new();
    for source in sources {
        let Some(tree) = output(
            "lsblk",
            &["--json", "--inverse", "--output", "NAME,TYPE,FSTYPE", &source],
        )
        .await
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else {
            continue;
        };
        collect_crypt_mappings(&tree, &mut mappings, &mut formats);
    }
    for mapping in interactive_crypt_mappings(&crypttab, &mappings) {
        let kind = crypttab_format(&crypttab, &mapping).or_else(|| formats.get(&mapping).copied());
        let title = kind.map(|kind| format!("{kind} disk encryption")).unwrap_or_else(|| "Disk encryption".into());
        report.issues.push(BootIssue {
            id: format!("linux-boot-unlock-{mapping}"), title,
            message: "To use \"Provider before login\" without entering a disk password after a restart, configure automatic unlocking for the volume shown below. It contains files used by hStudio and currently waits for a password during startup. Removing encryption reduces protection for data stored on your PC.".into(),
            scope: BootScope::Startup, blocks_now: false, resource_path: Some(mapping),
            action: Some(guide("https://www.freedesktop.org/software/systemd/man/latest/crypttab.html")),
            guide_url: None,
        });
    }
}

#[cfg(target_os = "linux")]
async fn linux_mount_dependencies(
    mounts: &str,
    paths: &[std::path::PathBuf],
    report: &mut BootDiagnostics,
) {
    let fstab = fs::read_to_string("/etc/fstab").unwrap_or_default();
    let targets = required_mount_targets(mounts, &fstab, paths);
    if targets.is_empty() {
        return;
    }
    let unit = format!("h-studio-{}.service", unsafe { libc::geteuid() });
    let Some(status) = output(
        "systemctl",
        &[
            "show",
            &unit,
            "--property=LoadState",
            "--property=Requires",
            "--property=After",
        ],
    )
    .await
    else {
        return;
    };
    if !status.lines().any(|line| line == "LoadState=loaded") {
        return;
    }
    let mut target_units = vec![];
    for target in targets {
        if let Some(unit) = output("systemd-escape", &["--path", "--suffix=mount", &target]).await {
            target_units.push((target, unit.trim().to_string()));
        }
    }
    let missing = missing_mount_dependencies(&status, &target_units);
    if !missing.is_empty() {
        report.issues.push(BootIssue {
            id: "linux-model-mount-dependencies".into(), title: "A resource volume is missing from startup setup".into(),
            message: "To make \"Provider before login\" wait for all required disks, stop the provider and select \"Update startup setup\". The updated service will wait for the model and project volumes shown below before starting. Encrypted volumes still need to be unlocked.".into(),
            scope: BootScope::Startup, blocks_now: false, resource_path: Some(missing.join(", ")), action: Some(BootAction { kind: BootActionKind::Repair, label: "Update startup setup".into(), url: String::new() }), guide_url: None,
        });
    }
}
#[cfg(any(target_os = "linux", all(test, unix)))]
fn resource_location(path: &Path) -> std::path::PathBuf {
    let mut parent = path;
    let mut remainder = vec![];
    loop {
        if let Ok(mut resolved) = parent.canonicalize() {
            for part in remainder.iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        let (Some(name), Some(next)) = (parent.file_name(), parent.parent()) else {
            return path.to_path_buf();
        };
        remainder.push(name);
        parent = next;
    }
}
#[cfg(any(target_os = "linux", all(test, unix)))]
fn required_mount_targets(mounts: &str, fstab: &str, paths: &[std::path::PathBuf]) -> Vec<String> {
    let mut targets = mounts
        .lines()
        .filter_map(|line| {
            line.split_once(" - ")
                .and_then(|(fields, _)| fields.split_whitespace().nth(4))
                .map(mount_unescape)
        })
        .collect::<Vec<_>>();
    targets.extend(
        fstab
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter_map(|line| line.split_whitespace().nth(1))
            .map(mount_unescape)
            .filter(|target| target.starts_with('/')),
    );
    let mut required = HashSet::new();
    for path in paths {
        let path = resource_location(path);
        if let Some(target) = targets
            .iter()
            .filter(|target| path.starts_with(target.as_str()))
            .max_by_key(|target| target.len())
        {
            if target != "/" {
                required.insert(target.clone());
            }
        }
    }
    let mut result = required.into_iter().collect::<Vec<_>>();
    result.sort();
    result
}
#[cfg(any(target_os = "linux", all(test, unix)))]
fn missing_mount_dependencies(status: &str, targets: &[(String, String)]) -> Vec<String> {
    let requires = status
        .lines()
        .find_map(|line| line.strip_prefix("Requires="))
        .unwrap_or("")
        .split_whitespace()
        .collect::<HashSet<_>>();
    let after = status
        .lines()
        .find_map(|line| line.strip_prefix("After="))
        .unwrap_or("")
        .split_whitespace()
        .collect::<HashSet<_>>();
    targets
        .iter()
        .filter(|(_, unit)| !requires.contains(unit.as_str()) || !after.contains(unit.as_str()))
        .map(|(target, _)| target.clone())
        .collect()
}

#[cfg(any(target_os = "linux", test))]
fn active_pam(text: &str, module: &str) -> bool {
    text.lines().any(|line| {
        if line.trim_start().starts_with('#') {
            return false;
        }
        let words = line.split_whitespace().collect::<Vec<_>>();
        words
            .first()
            .is_some_and(|kind| matches!(kind.trim_start_matches('-'), "auth" | "session"))
            && words
                .iter()
                .any(|word| *word == module || word.ends_with(&format!("/{module}")))
    })
}
#[cfg(any(target_os = "linux", test))]
fn mount_unescape(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}
#[cfg(any(target_os = "linux", test))]
fn mounted_source(mounts: &str, path: &Path) -> Option<String> {
    mounts
        .lines()
        .filter_map(|line| {
            let (fields, filesystem) = line.split_once(" - ")?;
            let mount = mount_unescape(fields.split_whitespace().nth(4)?);
            let source = mount_unescape(filesystem.split_whitespace().nth(1)?);
            path.starts_with(&mount).then_some((mount.len(), source))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, source)| source)
}
#[cfg(any(target_os = "linux", test))]
fn home_encryption(home: &str, mounts: &str, pam: &str, marker: bool) -> bool {
    mounts.lines().any(|line| {
        let Some((fields, filesystem)) = line.split_once(" - ") else {
            return false;
        };
        let mount = fields
            .split_whitespace()
            .nth(4)
            .map(mount_unescape)
            .unwrap_or_default();
        filesystem.starts_with("ecryptfs ") && Path::new(home).starts_with(mount)
    }) || marker && active_pam(pam, "pam_ecryptfs.so")
}
#[cfg(any(target_os = "linux", test))]
fn collect_crypt_mappings(
    value: &serde_json::Value,
    names: &mut HashSet<String>,
    formats: &mut std::collections::HashMap<String, &'static str>,
) {
    match value {
        serde_json::Value::Object(object) => {
            if object.get("type").and_then(|v| v.as_str()) == Some("crypt") {
                if let Some(name) = object.get("name").and_then(|v| v.as_str()) {
                    names.insert(name.into());
                    // In inverse lsblk output, immediate children are this
                    // mapping's backing devices. More distant ancestors may
                    // belong to a different, nested encryption layer.
                    if object.get("children").and_then(|v| v.as_array()).is_some_and(|children| {
                        children.iter().any(|child| child.get("fstype").and_then(|v| v.as_str()) == Some("crypto_LUKS"))
                    }) {
                        formats.insert(name.into(), "LUKS");
                    }
                }
            }
            for child in object.values() {
                collect_crypt_mappings(child, names, formats);
            }
        }
        serde_json::Value::Array(children) => {
            for child in children {
                collect_crypt_mappings(child, names, formats);
            }
        }
        _ => (),
    }
}
#[cfg(any(target_os = "linux", test))]
fn crypttab_format(config: &str, mapping: &str) -> Option<&'static str> {
    for line in config.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
        let words = line.split_whitespace().collect::<Vec<_>>();
        if words.first().copied() != Some(mapping) { continue; }
        for option in words.get(3).copied().unwrap_or("").split(',') {
            match option {
                "luks" => return Some("LUKS"),
                "plain" => return Some("dm-crypt (plain)"),
                "bitlk" => return Some("BitLocker"),
                "tcrypt" => return Some("TrueCrypt/VeraCrypt"),
                _ if option.starts_with("key-slot=") => return Some("LUKS"),
                _ => (),
            }
        }
    }
    None
}
#[cfg(any(target_os = "linux", test))]
fn interactive_crypt_mappings(crypttab: &str, active: &HashSet<String>) -> Vec<String> {
    let mut names = vec![];
    for line in crypttab
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
    {
        let words = line.split_whitespace().collect::<Vec<_>>();
        if words.len() < 3 || !active.contains(words[0]) || !matches!(words[2], "none" | "-") {
            continue;
        }
        let options = words.get(3).copied().unwrap_or("");
        if options.split(',').any(|option| {
            option.starts_with("tpm2-device=")
                || option.starts_with("fido2-device=")
                || option.starts_with("pkcs11-uri=")
        }) {
            continue;
        }
        names.push(words[0].into());
    }
    names
}

#[cfg(any(windows, test))]
fn windows_account_issue_for_sid(sid: &str) -> Option<BootIssue> {
    if !sid.starts_with("S-1-12-1-") { return None; }
    Some(BootIssue {
        id: "windows-entra-startup".into(),
        title: "Startup before login is unavailable for this account".into(),
        message: "To use hStudio with this account, open the app after signing in. \"Provider before login\" is unavailable for Microsoft Entra-only accounts because this setup does not support their passwordless background logon.".into(),
        scope: BootScope::Startup,
        blocks_now: false,
        resource_path: None,
        action: None,
        guide_url: None,
    })
}

/// Passive token inspection; no account lookup, shell or elevated access.
#[cfg(windows)]
pub(crate) fn windows_account_startup_issue() -> Option<BootIssue> {
    use std::{mem, ptr};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 { return None; }
    struct Token(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Token { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }
    let token = Token(token);
    let mut needed = 0;
    unsafe { GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut needed); }
    if needed < mem::size_of::<TOKEN_USER>() as u32 || needed > 65536 { return None; }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(mem::size_of::<usize>())];
    if unsafe { GetTokenInformation(token.0, TokenUser, buffer.as_mut_ptr().cast(), needed, &mut needed) } == 0 { return None; }
    let sid = unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let mut text = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 { return None; }
    let mut length = 0;
    unsafe { while *text.add(length) != 0 { length += 1; } }
    let identity = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe { LocalFree(text.cast()); }
    windows_account_issue_for_sid(&identity)
}

#[cfg(windows)]
fn windows_inspect(
    data: &Path,
    settings: &Settings,
    projects: &[String],
    report: &mut BootDiagnostics,
) {
    use std::os::windows::fs::MetadataExt;
    if let Some(issue) = windows_account_startup_issue() { report.issues.push(issue); }
    let mut paths = vec![(data.display().to_string(), BootScope::Storage)];
    paths.extend(
        settings
            .effective_profiles()
            .into_iter()
            .filter(|p| crate::model_configurations::discovery_available(settings, p))
            .flat_map(|p| p.required_files().map(|path| (path.to_owned(), BootScope::Models)).collect::<Vec<_>>()),
    );
    paths.extend(crate::downloads::images::profile_resource_paths(settings, None).into_iter()
        .map(|path| (path.to_string_lossy().into_owned(), BootScope::Models)));
    paths.extend(projects.iter().map(|p| (p.clone(), BootScope::Projects)));
    let mut seen = HashSet::new();
    for (path, scope) in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        if fs::metadata(&path).is_ok_and(|m| m.file_attributes() & 0x4000 != 0) {
            report.issues.push(BootIssue {
                id: format!("efs-resource-{}", report.issues.len()), title: "A provider resource uses Windows file encryption".into(),
                message: "To let \"Provider before login\" access this resource, move it to an unencrypted folder or turn off EFS for it in File Explorer → Properties → Advanced. Windows passwordless background logon cannot decrypt EFS-protected files.".into(),
                scope, blocks_now: false, resource_path: Some(path), action: Some(guide(WINDOWS_EFS)), guide_url: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temporary() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("h-studio-access-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn entra_only_account_notice_does_not_block_an_interactive_provider() {
        let issue = windows_account_issue_for_sid("S-1-12-1-100-200-300-400").unwrap();
        assert_eq!(issue.scope, BootScope::Startup);
        assert!(!issue.blocks_now);
        assert!(issue.action.is_none() && issue.guide_url.is_none());
        assert!(issue.message.contains("after signing in"));
        for sid in ["S-1-5-21-100-200-300-1000", "S-1-5-18", "S-1-5-80-1-2-3-4-5"] {
            assert!(windows_account_issue_for_sid(sid).is_none(), "{sid}");
        }
    }
    #[test]
    fn project_enumeration_reads_metadata_without_loading_history_or_following_links() {
        let data = temporary();
        let sessions = data.join("agent/sessions");
        fs::create_dir_all(&sessions).unwrap();
        let project = data.join("project").display().to_string();
        fs::write(sessions.join("a.json"), format!("{{\"id\":\"a\",\"projectDirectory\":{},\"messages\":[invalid history intentionally unread", serde_json::to_string(&project).unwrap())).unwrap();
        fs::write(
            sessions.join("b.json"),
            "{\"projectDirectory\":\"relative/path\"}",
        )
        .unwrap();
        fs::write(
            sessions.join("c.json"),
            "{\"projectDirectory\":\"/invalid\\n[Service]\"}",
        )
        .unwrap();
        assert_eq!(configured_project_directories(&data), vec![project]);
        fs::remove_dir_all(data).unwrap();
    }
    #[test]
    fn named_project_registry_includes_all_folders_without_requiring_a_chat() {
        let data=temporary();
        fs::create_dir_all(data.join("agent")).unwrap();
        let a=data.join("a").to_string_lossy().into_owned();
        let b=data.join("b").to_string_lossy().into_owned();
        fs::write(data.join("agent/projects.json"),serde_json::to_vec(&serde_json::json!([
            {"id":uuid::Uuid::new_v4().to_string(),"name":"Workspace","directories":[a,b,"relative","/invalid\n[Service]"],"sharedContext":true,"createdAt":"now","updatedAt":"now"}
        ])).unwrap()).unwrap();
        assert_eq!(configured_project_directories(&data),vec![a,b]);
        fs::remove_dir_all(data).unwrap();
    }
    #[test]
    fn filevault_notice_is_about_boot_and_includes_in_progress_states() {
        assert!(filevault_requires_unlock("FileVault is On."));
        assert!(filevault_requires_unlock(
            "Encryption in progress: Percent completed = 4.2"
        ));
        assert!(!filevault_requires_unlock("FileVault is Off."));
    }
    #[test]
    fn missing_model_does_not_block_external_chat_or_leave_probe_files() {
        let data = temporary();
        let settings = Settings {
            model_profiles: vec![crate::settings::ModelProfile {
                api_alias: "internal".into(),
                model_path: data.join("missing.gguf").display().to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let all = current_access(&data, &settings, None, vec![]);
        assert_eq!(all.issues.len(), 1);
        assert_eq!(all.issues[0].scope, BootScope::Models);
        assert!(all.issues[0].blocks_now);
        assert!(current_access(&data, &settings, Some(""), vec![])
            .issues
            .is_empty());
        assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
        fs::remove_dir(data).unwrap();
    }
    #[test]
    fn shared_models_are_checked_once_and_private_local_models_remain_required() {
        let data = temporary();
        let model = data.join("model.gguf");
        fs::write(&model, b"GGUF").unwrap();
        let profile = crate::settings::ModelProfile {
            model_path: model.display().to_string(),
            ..Default::default()
        };
        let mut settings = Settings {
            model_profiles: vec![profile.clone(), profile],
            ..Default::default()
        };
        assert!(current_access(&data, &settings, None, vec![]).issues.is_empty());
        fs::remove_file(model).unwrap();
        assert_eq!(
            current_access(&data, &settings, None, vec![]).issues.len(),
            1
        );
        for profile in &mut settings.model_profiles {
            profile.enabled = false;
        }
        assert_eq!(current_access(&data, &settings, None, vec![]).issues.len(), 1);
        fs::remove_dir(data).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn image_profiles_check_components_even_when_one_becomes_unavailable() {
        let data = temporary();
        let (model, _) = crate::image_generation::fake_engine(&data.join("resources"), "#!/bin/sh\nexit 0\n");
        let folder = data.join("image-models");
        let id = crate::downloads::images::test_image_install(&folder, &model.weights).await;
        let mut settings = Settings {
            download_directory: folder.to_string_lossy().into_owned(),
            model_directories: vec![],
            image_profiles: vec![crate::settings::ImageProfile {
                id: "image-profile".into(), is_default: false, api_alias: "illustration".into(), name: "Illustration".into(),
                image_model_id: id, enabled: true, image_size: None,
            }],
            ..Default::default()
        };
        assert!(current_access(&data, &settings, None, vec![]).issues.is_empty());
        let files = crate::downloads::images::profile_resource_paths(&settings, None);
        assert_eq!(files.len(), 1);
        fs::remove_file(&files[0]).unwrap();
        let alternative = data.join("other-image-models");
        crate::downloads::images::test_image_install(&alternative, &model.weights).await;
        settings.model_directories.push(alternative.to_string_lossy().into_owned());
        assert!(current_access(&data, &settings, None, vec![]).issues.is_empty());
        let alternative_files = crate::downloads::images::profile_resource_paths(&settings, None);
        fs::remove_file(&alternative_files[0]).unwrap();
        for selected in [None, Some("illustration"), Some("image-profile:illustration")] {
            let report = current_access(&data, &settings, selected, vec![]);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(report.issues[0].scope, BootScope::Models);
            assert_eq!(report.issues[0].resource_path.as_deref(), Some(files[0].to_string_lossy().as_ref()));
        }
        assert!(current_access(&data, &settings, Some(""), vec![]).issues.is_empty());
        settings.image_profiles[0].enabled = false;
        assert_eq!(current_access(&data, &settings, None, vec![]).issues.len(), 1,
            "A private local configuration still requires readable model files");
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn unavailable_chat_directory_is_a_current_blocker() {
        let data = temporary();
        fs::remove_dir(&data).unwrap();
        let report = current_access(&data, &Settings::default(), Some(""), vec![]);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].scope, BootScope::Storage);
        assert!(report.issues[0].blocks_now);
        assert!(!data.exists());
    }
    #[cfg(unix)]
    #[test]
    fn inaccessible_existing_storage_is_not_treated_as_a_missing_subfolder() {
        let data = temporary();
        let sessions = data.join("agent/sessions");
        fs::create_dir_all(sessions.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&sessions, &sessions).unwrap();
        let report = current_access(&data, &Settings::default(), Some(""), vec![]);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].scope, BootScope::Storage);
        assert_eq!(report.issues[0].resource_path.as_deref(), sessions.to_str());
        fs::remove_file(sessions).unwrap();
        fs::remove_dir_all(data).unwrap();
    }
    #[test]
    fn pam_only_is_not_evidence_that_the_current_home_is_encrypted() {
        let mounts = "44 1 8:1 / / rw - ext4 /dev/sda1 rw\n45 1 8:2 / /home/other rw - ecryptfs /home/.ecryptfs/other rw";
        assert_eq!(
            mounted_source(mounts, Path::new("/home/current/models/x")),
            Some("/dev/sda1".into())
        );
        assert_eq!(
            mounted_source(mounts, Path::new("/home/other/models/x")),
            Some("/home/.ecryptfs/other".into())
        );
        assert!(!home_encryption(
            "/home/current",
            mounts,
            "session optional pam_ecryptfs.so",
            false
        ));
        assert!(home_encryption("/home/other", mounts, "", false));
        assert!(!home_encryption(
            "/home/current",
            mounts,
            "# session optional pam_ecryptfs.so",
            true
        ));
        assert!(home_encryption(
            "/home/current",
            mounts,
            "session optional pam_ecryptfs.so",
            true
        ));
        assert!(!home_encryption(
            "/home/current",
            mounts,
            "password optional pam_ecryptfs.so",
            true
        ));
    }
    #[cfg(unix)]
    #[test]
    fn mount_checks_resolve_existing_symlink_ancestors() {
        let data = temporary();
        let target = data.join("actual-volume");
        fs::create_dir(&target).unwrap();
        let link = data.join("models");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            resource_location(&link.join("not-yet-downloaded.gguf")),
            target
                .canonicalize()
                .unwrap()
                .join("not-yet-downloaded.gguf")
        );
        fs::remove_dir_all(data).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn new_volume_dependency_drift_includes_fstab_volumes_which_are_not_yet_mounted() {
        let mounts = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 8:2 / /models rw - ext4 /dev/sdb1 rw";
        let fstab =
            "# /ignore comment\nUUID=a /projects ext4 defaults 0 2\nUUID=b none swap sw 0 0";
        let paths =
            ["/home/user/x", "/models/test.gguf", "/projects/test"].map(std::path::PathBuf::from);
        assert_eq!(
            required_mount_targets(mounts, fstab, &paths),
            vec!["/models", "/projects"]
        );
        let units = vec![
            ("/models".into(), "models.mount".into()),
            ("/projects".into(), "projects.mount".into()),
        ];
        assert_eq!(
            missing_mount_dependencies(
                "Requires=models.mount\nAfter=models.mount projects.mount",
                &units
            ),
            vec!["/projects"]
        );
        assert!(missing_mount_dependencies(
            "Requires=models.mount projects.mount\nAfter=models.mount projects.mount",
            &units
        )
        .is_empty());
    }
    #[test]
    fn crypttab_only_reports_in_use_interactive_mappings() {
        let active = HashSet::from(["root".into(), "tpm".into(), "keyfile".into()]);
        let config = "# comment\nroot UUID=a none luks\ntpm UUID=b none luks,tpm2-device=auto\nkeyfile UUID=c /etc/key luks\nother UUID=d none luks";
        assert_eq!(interactive_crypt_mappings(config, &active), vec!["root"]);
        let mut found = HashSet::new();
        let mut formats = std::collections::HashMap::new();
        collect_crypt_mappings(
            &serde_json::json!({"blockdevices":[{"name":"vg-root","type":"lvm","children":[{"name":"root","type":"crypt"}]}]}),
            &mut found,
            &mut formats,
        );
        assert_eq!(found, HashSet::from(["root".into()]));
        assert!(formats.is_empty());
    }
    #[test]
    fn disk_encryption_labels_require_format_evidence() {
        let config = "root UUID=a none\nforced UUID=b none luks\nraw UUID=c none plain\nwindows UUID=d none bitlk\ncontainer /file none tcrypt\nslot UUID=e none key-slot=1";
        assert_eq!(crypttab_format(config, "root"), None);
        assert_eq!(crypttab_format(config, "forced"), Some("LUKS"));
        assert_eq!(crypttab_format(config, "raw"), Some("dm-crypt (plain)"));
        assert_eq!(crypttab_format(config, "windows"), Some("BitLocker"));
        assert_eq!(crypttab_format(config, "container"), Some("TrueCrypt/VeraCrypt"));
        assert_eq!(crypttab_format(config, "slot"), Some("LUKS"));
        let mut found = HashSet::new();
        let mut formats = std::collections::HashMap::new();
        collect_crypt_mappings(&serde_json::json!({"blockdevices":[
            {"name":"root","type":"crypt","children":[{"name":"part1","type":"part","fstype":"crypto_LUKS"}]},
            {"name":"inner-plain","type":"crypt","children":[{"name":"logical","type":"lvm","children":[
                {"name":"outer","type":"crypt","children":[{"name":"part2","type":"part","fstype":"crypto_LUKS"}]}
            ]}]}
        ]}), &mut found, &mut formats);
        assert_eq!(formats.get("root"), Some(&"LUKS"));
        assert_eq!(formats.get("outer"), Some(&"LUKS"));
        assert!(!formats.contains_key("inner-plain"));
    }
}
