//! Desktop-only component setup. Download ownership stays with the GUI while
//! the provider consumes the verified cache on its next inference-runtime start.
use crate::{acceleration, service, CoreState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, sync::Mutex};
use tauri::State;

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preferences {
    dont_ask_again: bool,
}
static PREFERENCE_GATE: Mutex<()> = Mutex::new(());

fn preferences(data: &Path) -> Result<bool, String> {
    let path = data.join("acceleration-preferences.json");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(metadata)
            if metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() <= 4096 => {}
        _ => return Err("Cannot read acceleration preferences".into()),
    }
    let value: Preferences = serde_json::from_slice(
        &fs::read(path).map_err(|_| "Cannot read acceleration preferences")?,
    )
    .map_err(|_| "Cannot read acceleration preferences")?;
    Ok(value.dont_ask_again)
}
fn save_preferences(data: &Path, dismissed: bool) -> Result<bool, String> {
    let _gate = PREFERENCE_GATE
        .lock()
        .map_err(|_| "Acceleration preferences are busy")?;
    fs::create_dir_all(data).map_err(|_| "Cannot save acceleration preferences")?;
    let target = data.join("acceleration-preferences.json");
    let stage = data.join(format!(
        ".acceleration-preferences-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&stage)
            .map_err(|_| "Cannot save acceleration preferences")?;
        file.write_all(
            &serde_json::to_vec(&Preferences {
                dont_ask_again: dismissed,
            })
            .map_err(|_| "Cannot save acceleration preferences")?,
        )
        .map_err(|_| "Cannot save acceleration preferences")?;
        file.sync_all()
            .map_err(|_| "Cannot save acceleration preferences")?;
        drop(file);
        fs::rename(&stage, &target).map_err(|_| "Cannot save acceleration preferences")?;
        Ok(dismissed)
    })();
    let _ = fs::remove_file(stage);
    result
}

async fn status(state: &CoreState) -> Result<Value, String> {
    let settings = state.settings_snapshot()?;
    let value = state
        .acceleration
        .status(&state.data_dir, &state.resources, &settings)
        .await?;
    let mut value = serde_json::to_value(value).map_err(|error| error.to_string())?;
    if value["phase"] == "ready" {
        let active = match service::forward::<Value>(&state.data_dir, "get_snapshot", json!({}))
            .await
        {
            Some(Ok(snapshot)) => snapshot["runner"].clone(),
            Some(Err(_)) => {
                // Ownership is uncertain; never restart it automatically.
                value["restartRequired"] = json!(true);
                return Ok(value);
            }
            None => {
                let runner = state.observe_runner()?;
                json!({"active":runner.running,"runtimePath":runner.runtime_path,"pid":runner.pid})
            }
        };
        let data = state.data_dir.clone();
        let resources = state.resources.clone();
        let expected = tauri::async_runtime::spawn_blocking(move || {
            acceleration::cached_resources(&data, &resources)
                .and_then(|root| crate::runner::resolve_binary(&settings, &root).ok())
        })
        .await
        .map_err(|error| error.to_string())?;
        let current = active["runtimePath"].as_str().map(std::path::PathBuf::from);
        let current = current.map(|path| fs::canonicalize(&path).unwrap_or(path));
        let expected = expected.map(|path| fs::canonicalize(&path).unwrap_or(path));
        value["restartRequired"] = json!(
            active["active"] == true
                && active["pid"].is_number()
                && current.is_some()
                && expected.is_some()
                && current != expected
        );
    }
    Ok(value)
}

#[tauri::command]
pub(crate) async fn acceleration_status(state: State<'_, CoreState>) -> Result<Value, String> {
    status(state.inner()).await
}
#[tauri::command]
pub(crate) async fn start_acceleration_setup(
    state: State<'_, CoreState>,
    candidate_id: String,
) -> Result<Value, String> {
    let result = state
        .acceleration
        .start(
            state.data_dir.clone(),
            state.resources.clone(),
            state.settings_snapshot()?,
            candidate_id,
        )
        .await?;
    serde_json::to_value(result).map_err(|error| error.to_string())
}
#[tauri::command]
pub(crate) async fn cancel_acceleration_setup(
    state: State<'_, CoreState>,
) -> Result<Value, String> {
    serde_json::to_value(state.acceleration.cancel()).map_err(|error| error.to_string())
}
#[tauri::command]
pub(crate) async fn acceleration_prompt_dismissed(
    state: State<'_, CoreState>,
) -> Result<bool, String> {
    let data = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || preferences(&data))
        .await
        .map_err(|error| error.to_string())?
}
#[tauri::command]
pub(crate) async fn set_acceleration_prompt_dismissed(
    state: State<'_, CoreState>,
    dismissed: bool,
) -> Result<bool, String> {
    let data = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || save_preferences(&data, dismissed))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prompt_dismissal_survives_reopening_without_rewriting_provider_settings() {
        let root = std::env::temp_dir().join(format!(
            "hstudio-acceleration-pref-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("settings.json"), b"unchanged settings draft").unwrap();
        assert!(!preferences(&root).unwrap());
        assert!(save_preferences(&root, true).unwrap());
        assert!(preferences(&root).unwrap());
        assert_eq!(
            fs::read(root.join("settings.json")).unwrap(),
            b"unchanged settings draft"
        );
        assert!(!save_preferences(&root, false).unwrap());
        assert!(!preferences(&root).unwrap());
        assert!(!fs::read_dir(&root).unwrap().any(|entry| entry
            .unwrap()
            .path()
            .extension()
            .is_some_and(|ext| ext == "tmp")));
        fs::remove_dir_all(root).unwrap();
    }
}
