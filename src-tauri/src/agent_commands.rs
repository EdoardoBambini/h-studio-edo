//! The integrated agent belongs to the signed-in desktop, never the boot service.
use crate::{
    agent::{
        AgentApproval, AgentConfig, AgentEstimate, AgentManager, AgentSession, AgentSkill,
        AgentTarget,
    },
    agent_providers::{ExternalModel, ExternalModelInput},
    library, settings, CoreState,
};
use std::sync::Arc;
use tauri::{Manager, State};

async fn task<T: Send + 'static>(
    manager: &Arc<AgentManager>,
    f: impl FnOnce(Arc<AgentManager>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let manager = manager.clone();
    tauri::async_runtime::spawn_blocking(move || f(manager))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn agent_sessions(
    manager: State<'_, Arc<AgentManager>>,
) -> Result<Vec<AgentSession>, String> {
    task(&manager, |manager| manager.list()).await
}
#[tauri::command]
pub async fn agent_session(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<AgentSession, String> {
    task(&manager, move |manager| manager.get(&id)).await
}
#[tauri::command]
pub fn agent_draft() -> AgentSession {
    AgentSession::draft()
}
#[tauri::command]
pub async fn agent_create(
    manager: State<'_, Arc<AgentManager>>,
    project_directory: String,
    profile_alias: String,
    external_model_id: Option<String>,
) -> Result<AgentSession, String> {
    task(&manager, move |manager| match external_model_id {
        Some(id) => manager.create_selection(project_directory, profile_alias, Some(id)),
        None => manager.create(project_directory, profile_alias),
    })
    .await
}
#[tauri::command]
pub async fn agent_configure(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    profile_alias: String,
    config: AgentConfig,
    project_directory: Option<String>,
    external_model_id: Option<String>,
) -> Result<AgentSession, String> {
    task(&manager, move |manager| match external_model_id {
        Some(external_id) => manager.configure_selection(
            &id,
            profile_alias,
            config,
            project_directory,
            Some(external_id),
        ),
        None => match project_directory {
            Some(project) => manager.configure_project(&id, profile_alias, config, Some(project)),
            None => manager.configure(&id, profile_alias, config),
        },
    })
    .await
}
#[tauri::command]
pub async fn agent_delete(manager: State<'_, Arc<AgentManager>>, id: String) -> Result<(), String> {
    task(&manager, move |manager| manager.delete(&id)).await
}
#[tauri::command]
pub async fn agent_rename(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    title: String,
) -> Result<AgentSession, String> {
    task(&manager, move |manager| manager.rename(&id, title)).await
}
#[tauri::command]
pub async fn agent_external_models(
    manager: State<'_, Arc<AgentManager>>,
) -> Result<Vec<ExternalModel>, String> {
    task(&manager, move |manager| manager.providers.list()).await
}
#[tauri::command]
pub async fn agent_save_external_model(
    manager: State<'_, Arc<AgentManager>>,
    model: ExternalModelInput,
) -> Result<ExternalModel, String> {
    let saved = task(&manager, move |manager| manager.providers.save(model)).await?;
    manager.providers.refresh_metadata(&saved.id).await
}
#[tauri::command]
pub async fn agent_delete_external_model(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<(), String> {
    task(&manager, move |manager| manager.delete_external_model(&id)).await
}
#[tauri::command]
pub async fn agent_estimate(
    state: State<'_, CoreState>,
    manager: State<'_, Arc<AgentManager>>,
    id: Option<String>,
    draft: Option<AgentSession>,
) -> Result<AgentEstimate, String> {
    estimate_for_client(&state, &manager, id, draft).await
}
pub async fn estimate_for_client(
    state: &CoreState,
    manager: &Arc<AgentManager>,
    id: Option<String>,
    draft: Option<AgentSession>,
) -> Result<AgentEstimate, String> {
    // Settings/header reads only: model endpoints can wake sleeping children.
    let settings = state.settings_snapshot()?;
    task(&manager, move |manager| {
        let session = if let Some(id) = id {
            manager.get(&id)?
        } else {
            draft.ok_or("No chat to estimate")?
        };
        let context = if let Some(external) = session.external_model_id.as_deref() {
            manager
                .providers
                .get(external)
                .ok()
                .and_then(|model| model.context_tokens)
        } else {
            settings
                .effective_profiles()
                .iter()
                .find(|profile| profile.enabled && profile.api_alias == session.profile_alias)
                .and_then(|profile| {
                    library::read_profile_context_size(profile, settings.context_size)
                })
        };
        Ok(manager.estimate_session(&session)?.with_context(context))
    })
    .await
}

#[tauri::command]
pub async fn agent_skills(
    manager: State<'_, Arc<AgentManager>>,
    id: Option<String>,
    draft: Option<AgentSession>,
) -> Result<Vec<AgentSkill>, String> {
    task(&manager, move |manager| {
        let session = if let Some(id) = id {
            manager.get(&id)?
        } else {
            draft.ok_or("No chat to inspect")?
        };
        Ok(manager.skills_for_session(&session))
    })
    .await
}
#[tauri::command]
pub async fn agent_pending_approval(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<Option<AgentApproval>, String> {
    manager.pending_approval(&id)
}
#[tauri::command]
pub async fn agent_cancel(manager: State<'_, Arc<AgentManager>>, id: String) -> Result<(), String> {
    manager.cancel(&id)
}
#[tauri::command]
pub async fn agent_approve(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    approval_id: String,
    allow: bool,
) -> Result<(), String> {
    manager.approve(&id, &approval_id, allow)
}

fn validate_reasoning(
    config: &AgentConfig,
    metadata: Option<&crate::gguf::Metadata>,
) -> Result<(), String> {
    if let Some(effort) = &config.reasoning_effort {
        if !metadata
            .and_then(|m| m.capabilities.reasoning_effort_levels.as_ref())
            .is_some_and(|levels| levels.contains(effort))
        {
            return Err(
                "This reasoning level is not declared by the model. Choose Model default.".into(),
            );
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn agent_send(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    text: String,
) -> Result<String, String> {
    send_from_client(app, &state, &manager, id, text).await
}
pub async fn send_from_client(
    app: tauri::AppHandle,
    state: &CoreState,
    manager: &Arc<AgentManager>,
    id: String,
    text: String,
) -> Result<String, String> {
    let recorder = manager.clone();
    let failed_id = id.clone();
    let result = send_request(app, state, manager, id, text).await;
    if let Err(error) = &result {
        let error = error.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            recorder.record_send_error(&failed_id, error)
        })
        .await;
    }
    result
}

async fn send_request(
    app: tauri::AppHandle,
    state: &CoreState,
    manager: &Arc<AgentManager>,
    id: String,
    text: String,
) -> Result<String, String> {
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("Llama Deck is preparing to quit".into());
    }
    let session = manager.get(&id)?;
    if let Some(external_id) = session.external_model_id.as_deref() {
        let model = manager.providers.get(external_id)?;
        if let Some(effort) = session.config.reasoning_effort.as_deref() {
            if !model
                .reasoning_effort_levels
                .iter()
                .any(|level| level == effort)
            {
                return Err("This reasoning level is not configured for the external model. Choose Model default.".into());
            }
        }
        let target = manager.providers.target(external_id)?;
        return manager.send(app, id, text, target);
    }
    let owner = state.clone();
    let alias = session.profile_alias.clone();
    let config = session.config.clone();
    // Header reads and validation stay outside the UI thread. Request targets
    // cannot be supplied by a model or arbitrary webview input.
    let (settings, profile, context) = tauri::async_runtime::spawn_blocking(move || {
        let settings = owner.settings_snapshot()?;
        let profile = settings.effective_profiles().into_iter().find(|p| p.enabled && p.api_alias == alias).ok_or("Enable this API profile in Model library first")?;
        let metadata = crate::gguf::read(std::path::Path::new(&profile.model_path)).ok();
        validate_reasoning(&config, metadata.as_ref())?;
        if metadata.as_ref().is_some_and(|m| m.capabilities.tool_calls == Some(false)) {
            return Err("This model's template declares no tool support. Choose a profile with tool support for the agent.".into());
        }
        let context = library::profile_context_size(&profile, settings.context_size, metadata.as_ref().and_then(|m| m.context_length)).unwrap_or(0);
        Ok::<(settings::Settings, settings::ModelProfile, u32), String>((settings, profile, context))
    }).await.map_err(|error| error.to_string())??;
    let endpoint = format!("http://127.0.0.1:{}", settings.api_port);
    let response = state
        .client
        .get(format!("{endpoint}/health"))
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .map_err(|_| "Start the provider before sending a message")?;
    if !response.status().is_success() {
        return Err("The provider is not ready. Wait for startup to finish.".into());
    }
    manager.send(
        app,
        id,
        text,
        AgentTarget::internal(endpoint, profile.api_alias, context),
    )
}

#[tauri::command]
pub async fn choose_agent_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .set_title("Choose a project or skills folder")
            .blocking_pick_folder()
            .and_then(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
pub struct ConnectionIdentity {
    username: Option<String>,
}

/// Identity belongs to the signed-in GUI user, never a runner service account.
#[tauri::command]
pub async fn get_connection_identity() -> Result<ConnectionIdentity, String> {
    tauri::async_runtime::spawn_blocking(|| ConnectionIdentity {
        username: desktop_username().filter(|name| valid_username(name)),
    })
    .await
    .map_err(|error| error.to_string())
}
fn valid_username(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

#[cfg(unix)]
fn desktop_username() -> Option<String> {
    let mut size = 4096usize;
    loop {
        let mut buffer = vec![0u8; size];
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result = std::ptr::null_mut();
        let status = unsafe {
            libc::getpwuid_r(
                libc::geteuid(),
                &mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE && size < 1024 * 1024 {
            size *= 2;
            continue;
        }
        if status != 0 || result.is_null() || entry.pw_name.is_null() {
            return None;
        }
        return unsafe { std::ffi::CStr::from_ptr(entry.pw_name) }
            .to_str()
            .ok()
            .map(str::to_owned);
    }
}
#[cfg(windows)]
fn desktop_username() -> Option<String> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetUserNameW(buffer: *mut u16, size: *mut u32) -> i32;
    }
    let mut buffer = vec![0u16; 257];
    let mut size = buffer.len() as u32;
    if unsafe { GetUserNameW(buffer.as_mut_ptr(), &mut size) } == 0 {
        return None;
    }
    let used = usize::try_from(size).ok()?.checked_sub(1)?;
    String::from_utf16(buffer.get(..used)?).ok()
}
#[cfg(not(any(unix, windows)))]
fn desktop_username() -> Option<String> {
    None
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn desktop_identity_is_read_without_a_service_or_environment_guess() {
        let username = desktop_username().expect("The OS should resolve its signed-in test user");
        assert!(valid_username(&username));
        assert!(!valid_username(""));
        assert!(!valid_username("alice\ncommand"));
        assert!(!valid_username(&"a".repeat(257)));
    }
}

#[tauri::command]
pub async fn export_remote_ca(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let status = if let Some(result) =
        crate::service::forward(&state.data_dir, "get_remote_access", serde_json::json!({})).await
    {
        result?
    } else {
        crate::remote::status(&state).await
    };
    let certificate = status
        .ca_certificate
        .ok_or("Start secure access first to generate its public certificate")?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_title("Save public trust certificate")
            .set_file_name("llama-deck-ca.crt")
            .add_filter("Certificate", &["crt", "pem"])
            .blocking_save_file()
            .and_then(|path| path.into_path().ok())
        else {
            return Ok(None);
        };
        std::fs::write(&path, certificate.as_bytes()).map_err(|error| error.to_string())?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|error| error.to_string())?
}

pub fn cancel_all(app: &tauri::AppHandle) {
    if let Some(manager) = app.try_state::<Arc<AgentManager>>() {
        manager.cancel_all();
    }
}

pub async fn prepare_close(app: &tauri::AppHandle) -> Result<(), String> {
    let manager = app
        .try_state::<Arc<AgentManager>>()
        .map(|state| state.inner().clone());
    if let Some(manager) = manager {
        manager
            .prepare_close(std::time::Duration::from_secs(8))
            .await?;
    }
    Ok(())
}

pub fn cancel_close(app: &tauri::AppHandle) {
    if let Some(manager) = app.try_state::<Arc<AgentManager>>() {
        manager.cancel_close();
    }
}
