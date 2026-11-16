//! Bind the previous alias-only chat format without rewriting conversation
//! histories from a desktop process while a background owner is writing them.
use super::*;
use std::fs::{self, OpenOptions};

const INDEX_LIMIT: u64 = 128 * 1024;
fn with_index<T>(data: &Path, change: impl FnOnce(&mut BTreeMap<String, String>) -> Result<T, String>) -> Result<T, String> {
    let directory = data.join("agent");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(directory.join("model-selections.lock")).map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    let path = directory.join("model-selections.json");
    let mut index: BTreeMap<String, String> = match fs::metadata(&path) {
        Ok(meta) if meta.len() <= INDEX_LIMIT => serde_json::from_slice(&fs::read(&path).map_err(|error| error.to_string())?)
            .map_err(|_| "Saved chat model selections are invalid".to_owned())?,
        Ok(_) => return Err("Saved chat model selections exceed their storage limit".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(error) => return Err(error.to_string()),
    };
    let previous = index.clone();
    index.retain(|chat, config| Uuid::parse_str(chat).is_ok() && !config.is_empty() && config.len() <= 160
        && directory.join("sessions").join(format!("{chat}.json")).is_file());
    let result = change(&mut index)?;
    if index.len() > 256 { return Err("Saved chat model selections exceed their entry limit".into()); }
    if index != previous {
        use std::io::Write;
        let temporary = directory.join(format!(".model-selections-{}.tmp", Uuid::new_v4()));
        let saved = (|| {
            let mut options = OpenOptions::new(); options.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
            let mut file = options.open(&temporary).map_err(|error| error.to_string())?;
            let bytes = serde_json::to_vec(&index).map_err(|error| error.to_string())?;
            file.write_all(&bytes).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            drop(file);
            fs::rename(&temporary, &path).map_err(|error| error.to_string())
        })();
        if saved.is_err() { let _ = fs::remove_file(temporary); }
        saved?;
    }
    Ok(result)
}

pub(super) fn bind_loaded(data: &Path, sessions: &mut HashMap<String, AgentSession>, settings: &crate::settings::Settings) -> Result<(), String> {
    with_index(data, |index| {
        for session in sessions.values_mut().filter(|session| session.external_model_id.is_none()) {
            if session.profile_id.is_none() {
                session.profile_id = index.get(&session.id).cloned();
                if session.profile_id.is_none() {
                    if let Some((id, _)) = local_model_selection(settings, None, &session.profile_alias) {
                        index.insert(session.id.clone(), id.clone());
                        session.profile_id = Some(id);
                    }
                }
            }
            if let Some((id, alias)) = local_model_selection(settings, session.profile_id.as_deref(), &session.profile_alias) {
                session.profile_id = Some(id);
                session.profile_alias = alias;
            }
        }
        Ok(())
    })
}
pub(super) fn forget(data: &Path, id: &str) -> Result<(), String> {
    with_index(data, |index| { index.remove(id); Ok(()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_chat_binding_survives_alias_rename_and_alias_reuse_without_rewriting_history() {
        let root = std::env::temp_dir().join(format!("hstudio-chat-model-id-{}", Uuid::new_v4()));
        let manager = AgentManager::new(&root).unwrap();
        let chat = manager.create(String::new(), "original".into()).unwrap();
        drop(manager);
        let history = root.join("agent/sessions").join(format!("{}.json", chat.id));
        let before = std::fs::read(&history).unwrap();
        let mut settings = crate::settings::Settings { model_profiles: vec![crate::settings::ModelProfile {
            id: "stable".into(), api_alias: "original".into(), model_path: root.join("model.gguf").to_string_lossy().into(),
            enabled: false, ..Default::default()
        }], ..Default::default() };
        crate::settings::save(&root.join("settings.json"), &settings).unwrap();
        let loaded = AgentManager::new(&root).unwrap();
        assert_eq!(loaded.get(&chat.id).unwrap().profile_id.as_deref(), Some("stable"));
        assert_eq!(std::fs::read(&history).unwrap(), before, "index migration must not rewrite owner history");
        drop(loaded);
        settings.model_profiles[0].api_alias = "renamed".into();
        crate::settings::save(&root.join("settings.json"), &settings).unwrap();
        let loaded = AgentManager::new(&root).unwrap();
        let selected = loaded.get(&chat.id).unwrap();
        assert_eq!(selected.profile_id.as_deref(), Some("stable"));
        assert_eq!(selected.profile_alias, "renamed");
        assert_eq!(selected.updated_at, chat.updated_at);
        assert_eq!(std::fs::read(&history).unwrap(), before);
        drop(loaded);
        settings.model_profiles[0].id = "replacement".into();
        settings.model_profiles[0].api_alias = "original".into();
        crate::settings::save(&root.join("settings.json"), &settings).unwrap();
        let loaded = AgentManager::new(&root).unwrap();
        assert_eq!(loaded.get(&chat.id).unwrap().profile_id.as_deref(), Some("stable"));
        assert!(loaded.bind_local_selection(&chat.id, &settings).is_err(), "an alias reused by a different config must not steal the chat");
        loaded.delete(&chat.id).unwrap();
        let index: BTreeMap<String,String> = serde_json::from_slice(&std::fs::read(root.join("agent/model-selections.json")).unwrap()).unwrap();
        assert!(!index.contains_key(&chat.id));
        drop(loaded); std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_model_ids_keep_custom_variant_selection_and_global_inheritance() {
        let root = std::env::temp_dir().join(format!("hstudio-chat-model-variant-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut settings = crate::settings::Settings { model_profiles: vec![crate::settings::ModelProfile {
            id: "variant".into(), api_alias: "custom".into(), model_path: root.join("model.gguf").to_string_lossy().into(),
            enabled: false, context_size: None, gpu_layers: None, ..Default::default()
        }], ..Default::default() };
        crate::settings::save(&root.join("settings.json"), &settings).unwrap();
        let manager = AgentManager::new(&root).unwrap();
        let chat = manager.create_selection_with_profile(String::new(), "stale-ui-alias".into(), None, Some("variant".into())).unwrap();
        assert_eq!(chat.profile_alias, "custom");
        assert_eq!(chat.profile_id.as_deref(), Some("variant"));
        assert!(manager.create_selection_with_profile(String::new(), "custom".into(), None, Some("removed".into())).is_err());
        settings.context_size = 8192;
        settings.model_profiles[0].api_alias = "new-custom".into();
        crate::settings::save(&root.join("settings.json"), &settings).unwrap();
        let bound = manager.bind_local_selection(&chat.id, &settings).unwrap();
        assert_eq!(bound.profile_alias, "new-custom");
        assert_eq!(bound.profile_id, chat.profile_id);
        assert!(settings.model_profiles[0].context_size.is_none());
        assert_eq!(crate::library::read_profile_context_size(&settings.model_profiles[0], settings.context_size), Some(8192));
        drop(manager); std::fs::remove_dir_all(root).unwrap();
    }
}
