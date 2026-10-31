//! One-time import after the application identifier changed. The previous
//! installation is left intact; models and OS service registrations are not copied.
use std::{fs, path::Path};

const PREVIOUS_ID: &str = "io.llamadeck.desktop";
const MAX_FILES: usize = 20_000;

#[cfg(target_os = "macos")]
fn root_owned_paths(paths: &[&str]) -> bool {
    use std::os::unix::fs::MetadataExt;
    paths.iter().all(|path| {
        fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.uid() == 0
                && metadata.mode() & 0o022 == 0
                && !metadata.file_type().is_symlink()
        })
    })
}

/// Reuse an already authorized network daemon without another sign-in or IP
/// change. New installations always use the current application identifiers.
#[cfg(target_os = "macos")]
pub(crate) async fn previous_tailscale_cli() -> Option<std::path::PathBuf> {
    const ROOT: &str = "/Library/Application Support/Llama Deck/Tailscale";
    let cli = format!("{ROOT}/bin/tailscale");
    let daemon = format!("{ROOT}/bin/tailscaled");
    if !root_owned_paths(&[
        "/Library/Application Support",
        "/Library/Application Support/Llama Deck",
        ROOT,
        "/Library/LaunchDaemons/com.llamadeck.tailscaled.plist",
        &cli,
        &daemon,
    ]) {
        return None;
    }
    let mut command = tokio::process::Command::new("/bin/launchctl");
    command
        .args(["print", "system/com.llamadeck.tailscaled"])
        .kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), command.output())
        .await
        .ok()?
        .ok()?;
    (output.status.success() && String::from_utf8_lossy(&output.stdout).contains("state = running"))
        .then(|| cli.into())
}

#[cfg(target_os = "macos")]
pub(crate) fn previous_power_directory() -> Option<&'static Path> {
    const DIRECTORY: &str = "/Library/Application Support/Llama Deck Power";
    root_owned_paths(&[
        "/Library/Application Support",
        DIRECTORY,
        "/Library/LaunchDaemons/app.llamadeck.power.plist",
    ])
    .then(|| Path::new(DIRECTORY))
}

#[cfg(target_os = "macos")]
pub(crate) fn previous_power_cleanup() -> &'static str {
    if previous_power_directory().is_none() {
        return "";
    }
    "\nif /bin/launchctl print system/app.llamadeck.power >/dev/null 2>&1; then /bin/launchctl bootout system/app.llamadeck.power; fi\n/bin/rm -f '/Library/LaunchDaemons/app.llamadeck.power.plist' '/Library/Application Support/Llama Deck Power/sample.sh' '/Library/Application Support/Llama Deck Power/sample.next' '/Library/Application Support/Llama Deck Power/sample.txt'\n/bin/rmdir '/Library/Application Support/Llama Deck Power' 2>/dev/null || true\n"
}

fn private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir(path).map_err(|e| e.to_string())?;
    crate::agent_providers::protect_path(path, true)?;
    Ok(())
}

fn copy_data(source: &Path, destination: &Path, count: &mut usize) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(source) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    // Never follow a model mount, private credential link or stale IPC endpoint.
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Ok(());
        }
    }
    *count += 1;
    if *count > MAX_FILES {
        return Err("Too many files in the previous app data folder".into());
    }
    if metadata.is_dir() {
        private_dir(destination)?;
        for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_data(&entry.path(), &destination.join(entry.file_name()), count)?;
        }
    } else if metadata.is_file() {
        let name = source
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_lowercase();
        if name.ends_with(".gguf") || name.ends_with(".part") || metadata.len() > 16 * 1024 * 1024 {
            return Ok(());
        }
        fs::copy(source, destination).map_err(|e| e.to_string())?;
        crate::agent_providers::protect_path(destination, false)?;
    }
    Ok(())
}

/// Returns the former before-login choice when data was imported. New service
/// identities need their own explicit installation and authorization.
pub(crate) fn import_previous_data(destination: &Path) -> Result<Option<bool>, String> {
    fn empty_or_missing(path: &Path) -> Result<bool, String> {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error.to_string()),
            Ok(value) if value.is_dir() && !value.file_type().is_symlink() => {
                Ok(fs::read_dir(path)
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_none())
            }
            Ok(_) => Ok(false),
        }
    }
    if !empty_or_missing(destination)? {
        return Ok(None);
    }
    let Some(parent) = destination.parent() else {
        return Ok(None);
    };
    let previous = parent.join(PREVIOUS_ID);
    let Ok(root) = fs::symlink_metadata(&previous) else {
        return Ok(None);
    };
    if !root.is_dir() || root.file_type().is_symlink() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if root.uid() != unsafe { libc::geteuid() } {
            return Ok(None);
        }
    }
    let settings_path = previous.join("settings.json");
    let Ok(metadata) = fs::symlink_metadata(&settings_path) else {
        return Ok(None);
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 8 * 1024 * 1024
    {
        return Ok(None);
    }
    let mut settings: serde_json::Value =
        serde_json::from_slice(&fs::read(settings_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if !settings.is_object() {
        return Err("The previous app configuration is not a JSON object".into());
    }
    let boot = settings["runnerBeforeLogin"].as_bool().unwrap_or(false);
    if boot {
        if let Some(startup) = settings
            .get("bootDesktopStartup")
            .and_then(serde_json::Value::as_object)
            .cloned()
        {
            for field in [
                "appAutostart",
                "runnerAutostart",
                "startMinimized",
                "closeToTray",
            ] {
                if let Some(value) = startup.get(field) {
                    settings[field] = value.clone();
                }
            }
        } else {
            for field in [
                "appAutostart",
                "runnerAutostart",
                "startMinimized",
                "closeToTray",
            ] {
                settings[field] = false.into();
            }
        }
        settings["runnerBeforeLogin"] = false.into();
        if let Some(object) = settings.as_object_mut() {
            object.remove("bootDesktopStartup");
        }
    }
    // The old OS login entry launches the old app. A new entry is created only
    // when the user explicitly enables startup for this application identity.
    settings["appAutostart"] = false.into();
    let stage = parent.join(format!(".h-studio-import-{}", uuid::Uuid::new_v4()));
    private_dir(&stage)?;
    let result = (|| {
        let mut count = 0;
        for name in ["agent", "remote-access", "updates", "downloads.json"] {
            copy_data(&previous.join(name), &stage.join(name), &mut count)?;
        }
        crate::remote::secure_write(
            &stage.join("settings.json"),
            &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
        )?;
        // Another instance may have initialized the new directory during the copy.
        if !empty_or_missing(destination)? {
            return Ok(None);
        }
        if destination.exists() {
            fs::remove_dir(destination).map_err(|e| e.to_string())?;
        }
        fs::rename(&stage, destination).map_err(|e| e.to_string())?;
        Ok(Some(boot))
    })();
    if stage.exists() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_profiles_chats_and_credentials_without_models_or_old_services() {
        let root = std::env::temp_dir().join(format!("h-studio-branding-{}", uuid::Uuid::new_v4()));
        let old = root.join(PREVIOUS_ID);
        fs::create_dir_all(old.join("agent/sessions")).unwrap();
        fs::create_dir_all(old.join("agent/connections")).unwrap();
        fs::write(old.join("agent/connections/credentials.json"), "private fixture").unwrap();
        fs::create_dir_all(old.join("service")).unwrap();
        let settings = serde_json::json!({"runnerBeforeLogin":true,"modelDirectories":["/existing/models"],"downloadDirectory":"/existing/downloads","bootDesktopStartup":{"runnerAutostart":false,"appAutostart":true,"startMinimized":false,"closeToTray":false}});
        fs::write(old.join("settings.json"), settings.to_string()).unwrap();
        fs::write(old.join("agent/sessions/chat.json"), "saved conversation").unwrap();
        fs::write(old.join("agent/sessions/model.gguf"), "do not copy").unwrap();
        fs::write(old.join("service/installation.json"), "old identity").unwrap();
        let new = root.join("io.hstudio.desktop");
        fs::create_dir(&new).unwrap();
        assert_eq!(import_previous_data(&new).unwrap(), Some(true));
        assert_eq!(
            fs::read_to_string(new.join("agent/sessions/chat.json")).unwrap(),
            "saved conversation"
        );
        assert!(!new.join("service").exists());
        assert_eq!(fs::read_to_string(new.join("agent/connections/credentials.json")).unwrap(), "private fixture");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(new.join("agent/connections/credentials.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!new.join("agent/sessions/model.gguf").exists());
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(new.join("settings.json")).unwrap()).unwrap();
        assert_eq!(saved["modelDirectories"], settings["modelDirectories"]);
        assert_eq!(saved["downloadDirectory"], "/existing/downloads");
        assert_eq!(saved["runnerBeforeLogin"], false);
        assert_eq!(saved["appAutostart"], false);
        assert_eq!(saved["runnerAutostart"], false);
        assert!(!saved
            .as_object()
            .unwrap()
            .contains_key("bootDesktopStartup"));
        assert_eq!(import_previous_data(&new).unwrap(), None);
        assert!(old.join("service/installation.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn import_never_follows_credential_or_model_symlinks() {
        use std::os::unix::fs::symlink;
        let root =
            std::env::temp_dir().join(format!("h-studio-branding-link-{}", uuid::Uuid::new_v4()));
        let old = root.join(PREVIOUS_ID);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("settings.json"), "{}").unwrap();
        fs::write(root.join("secret"), "outside").unwrap();
        symlink(root.join("secret"), old.join("updates")).unwrap();
        let new = root.join("io.hstudio.desktop");
        assert_eq!(import_previous_data(&new).unwrap(), Some(false));
        assert!(!new.join("updates").exists());
        assert_eq!(fs::read_to_string(root.join("secret")).unwrap(), "outside");
        fs::remove_dir_all(root).unwrap();
    }
}
