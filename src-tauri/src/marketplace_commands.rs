use crate::{agent::AgentManager, agent_commands, marketplaces, CoreState};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use tauri::State;
async fn mutate(
    manager: Arc<AgentManager>,
    work: impl FnOnce(&AgentManager) -> Result<(), String> + Send + 'static,
) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || {
        let _operation = manager.begin_local_operation()?;
        work(&manager)?;
        Ok(Value::Null)
    })
    .await
    .map_err(|_| "The settings operation could not complete".to_owned())?
}

pub(crate) async fn dispatch(
    manager: Arc<AgentManager>,
    command: &str,
    args: Value,
) -> Option<Result<Value, String>> {
    let data = manager.data_dir().to_path_buf();
    let (_tx, mut cancel) = tokio::sync::watch::channel(false);
    Some(match command {
        "marketplaces_list" => serde_json::to_value(match marketplaces::list(&data) {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        })
        .map_err(|e| e.to_string()),
        "marketplaces_save" => match serde_json::from_value(args["marketplace"].clone()) {
            Ok(input) => marketplaces::save(&data, input)
                .and_then(|value| serde_json::to_value(value).map_err(|e| e.to_string())),
            Err(error) => Err(error.to_string()),
        },
        "marketplaces_remove" => {
            marketplaces::remove(&data, args["id"].as_str().unwrap_or("")).map(|_| Value::Null)
        }
        "marketplaces_reorder" => match serde_json::from_value::<Vec<String>>(args["sourceIds"].clone()) {
            Ok(ids) => marketplaces::reorder(&data, args["kind"].as_str().unwrap_or(""), &ids)
                .and_then(|value| serde_json::to_value(value).map_err(|e| e.to_string())),
            Err(_) => Err("Choose the current marketplace order".into()),
        },
        "marketplaces_sync" => {
            manager.catalog_read(marketplaces::sync_sources(&data, args["kind"].as_str().unwrap_or(""), &mut cancel))
                .await
                .and_then(|value| serde_json::to_value(value).map_err(|e| e.to_string()))
        }
        "marketplaces_refresh" => {
            manager.catalog_read(marketplaces::refresh(&data, args["id"].as_str().unwrap_or(""), &mut cancel))
                .await
                .and_then(|value| serde_json::to_value(value).map_err(|e| e.to_string()))
        }
        "marketplace_entries" => {
            manager.catalog_read(marketplaces::entries(
                &data,
                args["kind"].as_str().unwrap_or(""),
                args["query"].as_str().unwrap_or(""),
                args["sourceId"].as_str(),
                args["cursor"].as_str(),
                &mut cancel,
            ))
            .await
        }
        "marketplace_installed" => marketplaces::installed_entries(&manager).and_then(|entries| {
            serde_json::to_value(entries).map_err(|_| "Cannot serialize installed packages".into())
        }),
        "marketplace_uninstall" => {
            marketplaces::uninstall(
                manager,
                args["sourceId"].as_str().unwrap_or(""),
                args["entryId"].as_str().unwrap_or(""),
            )
            .await
        }
        "marketplace_detail" => marketplaces::detail(
            &manager,
            args["sourceId"].as_str().unwrap_or(""),
            args["entryId"].as_str().unwrap_or(""),
        )
        .and_then(|entry| {
            serde_json::to_value(entry).map_err(|_| "Cannot serialize marketplace details".into())
        }),
        "marketplace_set_enabled" => match args["enabled"].as_bool() {
            Some(enabled) => {
                let source = args["sourceId"].as_str().unwrap_or("").to_owned();
                let entry = args["entryId"].as_str().unwrap_or("").to_owned();
                mutate(manager, move |manager| {
                    marketplaces::set_enabled(manager, &source, &entry, enabled)
                })
                .await
            }
            None => Err("Choose whether to enable this item".into()),
        },
        "integration_skill_detail" => {
            crate::integration_skills::detail(&manager, args["id"].as_str().unwrap_or(""))
        }
        "integration_set_skill_enabled" => match args["enabled"].as_bool() {
            Some(enabled) => {
                let id = args["id"].as_str().unwrap_or("").to_owned();
                mutate(manager, move |manager| {
                    crate::integration_skills::set_enabled(manager, &id, enabled)
                })
                .await
            }
            None => Err("Choose whether to enable this skill".into()),
        },
        "integration_set_enabled" => match args["enabled"].as_bool() {
            Some(enabled) => {
                let id = args["id"].as_str().unwrap_or("").to_owned();
                mutate(manager, move |manager| {
                    manager.integrations.set_enabled(&id, enabled)
                })
                .await
            }
            None => Err("Choose whether to enable this plugin".into()),
        },
        "marketplace_install" => {
            marketplaces::install(
                manager,
                args["sourceId"].as_str().unwrap_or(""),
                args["entryId"].as_str().unwrap_or(""),
                args["revision"].as_str().unwrap_or(""),
                &mut cancel,
            )
            .await
        }
        _ => return None,
    })
}
async fn execute(manager: &Arc<AgentManager>, command: &str, args: Value) -> Result<Value, String> {
    if let Some(result) = agent_commands::forward_agent(manager, command, args.clone()).await {
        return result;
    }
    if matches!(
        command,
        "marketplaces_list"
            | "integration_skill_detail"
            | "marketplace_detail"
            | "marketplace_installed"
    ) {
        return dispatch(manager.clone(), command, args)
            .await
            .ok_or("Unknown marketplace command")?;
    }
    let _operation = manager.begin_local_operation()?;
    dispatch(manager.clone(), command, args)
        .await
        .ok_or("Unknown marketplace command")?
}
#[tauri::command]
pub async fn marketplace_installed(manager: State<'_, Arc<AgentManager>>) -> Result<Value, String> {
    execute(&manager, "marketplace_installed", json!({})).await
}
#[tauri::command]
pub async fn marketplace_uninstall(
    manager: State<'_, Arc<AgentManager>>,
    source_id: String,
    entry_id: String,
) -> Result<Value, String> {
    execute(
        &manager,
        "marketplace_uninstall",
        json!({"sourceId":source_id,"entryId":entry_id}),
    )
    .await
}
#[tauri::command]
pub async fn marketplace_detail(
    manager: State<'_, Arc<AgentManager>>,
    source_id: String,
    entry_id: String,
) -> Result<Value, String> {
    execute(
        &manager,
        "marketplace_detail",
        json!({"sourceId":source_id,"entryId":entry_id}),
    )
    .await
}
#[tauri::command]
pub async fn marketplace_set_enabled(
    manager: State<'_, Arc<AgentManager>>,
    source_id: String,
    entry_id: String,
    enabled: bool,
) -> Result<Value, String> {
    execute(
        &manager,
        "marketplace_set_enabled",
        json!({"sourceId":source_id,"entryId":entry_id,"enabled":enabled}),
    )
    .await
}
#[tauri::command]
pub async fn integration_skill_detail(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<Value, String> {
    execute(&manager, "integration_skill_detail", json!({"id":id})).await
}
#[tauri::command]
pub async fn integration_set_skill_enabled(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    enabled: bool,
) -> Result<Value, String> {
    execute(
        &manager,
        "integration_set_skill_enabled",
        json!({"id":id,"enabled":enabled}),
    )
    .await
}
#[tauri::command]
pub async fn integration_set_enabled(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    enabled: bool,
) -> Result<Value, String> {
    execute(
        &manager,
        "integration_set_enabled",
        json!({"id":id,"enabled":enabled}),
    )
    .await
}
#[tauri::command]
pub async fn marketplaces_list(manager: State<'_, Arc<AgentManager>>) -> Result<Value, String> {
    execute(&manager, "marketplaces_list", json!({})).await
}
#[tauri::command]
pub async fn marketplaces_save(
    manager: State<'_, Arc<AgentManager>>,
    marketplace: marketplaces::MarketplaceInput,
) -> Result<Value, String> {
    execute(
        &manager,
        "marketplaces_save",
        json!({"marketplace":marketplace}),
    )
    .await
}
#[tauri::command]
pub async fn marketplaces_remove(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<Value, String> {
    execute(&manager, "marketplaces_remove", json!({"id":id})).await
}
#[tauri::command]
pub async fn marketplaces_reorder(
    manager: State<'_, Arc<AgentManager>>,
    kind: String,
    source_ids: Vec<String>,
) -> Result<Value, String> {
    execute(&manager, "marketplaces_reorder", json!({"kind":kind,"sourceIds":source_ids})).await
}
#[tauri::command]
pub async fn marketplaces_sync(
    manager: State<'_, Arc<AgentManager>>,
    kind: String,
) -> Result<Value, String> {
    execute(&manager, "marketplaces_sync", json!({"kind":kind})).await
}
#[tauri::command]
pub async fn marketplaces_refresh(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<Value, String> {
    execute(&manager, "marketplaces_refresh", json!({"id":id})).await
}
#[tauri::command]
pub async fn marketplace_entries(
    manager: State<'_, Arc<AgentManager>>,
    kind: String,
    query: String,
    source_id: Option<String>,
    cursor: Option<String>,
) -> Result<Value, String> {
    execute(
        &manager,
        "marketplace_entries",
        json!({"kind":kind,"query":query,"sourceId":source_id,"cursor":cursor}),
    )
    .await
}
#[tauri::command]
pub async fn marketplace_install(
    state: State<'_, CoreState>,
    manager: State<'_, Arc<AgentManager>>,
    source_id: String,
    entry_id: String,
    revision: String,
) -> Result<Value, String> {
    // GGUF transfers belong to the desktop queue even when a configured boot
    // provider is stopped. Resolving a reviewed model only reads source metadata.
    let result =
        match marketplaces::prepare_model(&state.data_dir, &source_id, &entry_id, &revision) {
            Ok(model) => model,
            Err(_) => {
                execute(
                    &manager,
                    "marketplace_install",
                    json!({"sourceId":source_id,"entryId":entry_id,"revision":revision}),
                )
                .await?
            }
        };
    if result["kind"] == "modelDownload" {
        if state
            .gui_exit_state
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
        {
            return Err("hStudio is preparing to quit".into());
        }
        let settings = state.settings_snapshot()?;
        if settings.download_directory.is_empty() {
            return Err("Choose a download folder in Settings first".into());
        }
        let models = state
            .library
            .lock()
            .map_err(|_| "Library unavailable")?
            .clone();
        let job = crate::downloads::start_custom(
            state.downloads.clone(),
            PathBuf::from(settings.download_directory),
            result,
            models,
        )
        .await?;
        return Ok(json!({"kind":"modelDownload","job":job}));
    }
    Ok(result)
}
#[tauri::command]
pub async fn marketplaces_choose_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .add_filter("Marketplace", &["json"])
            .blocking_pick_file()
            .and_then(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn integration_choose_icon(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let path = app
            .dialog()
            .file()
            .add_filter("Icon image", &["png", "jpg", "jpeg", "webp", "gif"])
            .blocking_pick_file()
            .and_then(|path| path.into_path().ok());
        path.map(|path| crate::integration_icons::from_path(&path))
            .transpose()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn passive_marketplace_list_remains_available_during_owner_handoff() {
        let directory = std::env::temp_dir().join(format!(
            "hstudio-marketplace-handoff-{}",
            uuid::Uuid::new_v4()
        ));
        let manager = Arc::new(AgentManager::new(&directory).unwrap());
        manager.prepare_service_handoff().unwrap();
        let sources = execute(&manager, "marketplaces_list", json!({}))
            .await
            .unwrap();
        assert!(sources
            .as_array()
            .unwrap()
            .iter()
            .any(|source| source["id"] == "huggingface"));
        assert!(execute(&manager, "marketplaces_save", json!({}))
            .await
            .unwrap_err()
            .contains("ownership"));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
