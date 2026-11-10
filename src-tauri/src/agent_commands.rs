//! Desktop commands delegate to the active provider owner, including before-login services.
use crate::{
    agent::{
        AgentApproval, AgentConfig, AgentEstimate, AgentManager, AgentSession, AgentSkill,
        AgentTarget,
    },
    agent_providers::{ExternalModel, ExternalModelInput},
    library, settings, CoreState,
};
use std::sync::Arc;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tauri::Emitter;
use tauri::{Manager, State};

/// Passive chat inspection remains available while the optional boot provider
/// is stopped. Mutations still belong to that provider until it is restarted.
fn read_only_agent_command(command: &str) -> bool {
    matches!(command, "agent_sessions_page" | "agent_session" | "agent_external_models" | "agent_estimate" | "agent_skills" | "agent_pending_approval" | "integrations_list" | "integration_skills" | "integration_catalog_entry" | "marketplaces_list" | "integration_skill_detail" | "marketplace_detail" | "marketplace_installed" | "agent_read_artifact")
}
pub(crate) async fn forward_agent<T: DeserializeOwned>(manager: &Arc<AgentManager>, command: &str, args: Value) -> Option<Result<T, String>> {
    if let Some(result) = crate::service::forward(manager.data_dir(), "agent_command", json!({"command":command,"args":args})).await {
        manager.mark_service_owned();
        return Some(result);
    }
    let saved_settings = match settings::load(&manager.data_dir().join("settings.json")) {
        Ok(settings) => settings,
        Err(error) => return Some(Err(error)),
    };
    if manager.handoff_pending() {
        // Opening chat can display the frozen local snapshot during a handoff.
        // Never refresh its store or allow writes while ownership is unsettled.
        return if read_only_agent_command(command) { None }
            else { Some(Err("Provider ownership is changing. Wait for setup to finish.".into())) };
    }
    if saved_settings.runner_before_login && !read_only_agent_command(command) {
        return Some(Err("The provider service is unavailable. Start it or turn off startup before login in Settings.".into()));
    }
    let local = manager.clone();
    match tokio::task::spawn_blocking(move || local.refresh_after_service()).await {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(Err(error)),
        Err(error) => Some(Err(error.to_string())),
    }
}
/// Relay the daemon's single agent execution into the desktop event stream.
/// Bounded history handles reconnects; only the daemon executes remote turns.
pub(crate) fn relay_service_events(app: tauri::AppHandle, core: CoreState) {
    tauri::async_runtime::spawn(async move {
        let mut after = 0;
        let mut connected = false;
        loop {
            if core.gui_exit_state.load(std::sync::atomic::Ordering::Acquire) == 2 { break; }
            if let Some(result) = crate::service::forward::<crate::agent::AgentEventBatch>(&core.data_dir, "agent_events", json!({"after":after})).await {
                match result {
                    Ok(batch) => {
                        let resync = !connected || batch.reset;
                        if resync {
                            // A daemon restart or a missed event window refreshes the
                            // selected session as well as the conversation list.
                            // A single reset refreshes the list and selected chat.
                            // Emitting once per stored chat would cause duplicate IPC reads.
                            let _ = app.emit("agent-event", crate::agent::AgentEvent {session_id:String::new(),run_id:String::new(),kind:"session_changed".into(),text:Some("updated".into()),approval:None});
                        }
                        // Replaying deltas after a full session refresh would
                        // append text the snapshot already contains.
                        if !resync { for event in batch.events { let _ = app.emit("agent-event", event.event); } }
                        after = batch.sequence;
                        connected = true;
                    }
                    Err(_) => { connected = false; after = 0; }
                }
            } else { connected = false; after = 0; }
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        }
    });
}

async fn task<T: Send + 'static>(
    manager: &Arc<AgentManager>,
    f: impl FnOnce(Arc<AgentManager>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let manager = manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = manager.begin_local_operation()?;
        f(manager)
    })
        .await
        .map_err(|error| error.to_string())?
}

// Read-only snapshots cannot race a service restart into a second writer.
// Do not route these through the mutation gate: the remote-chat supervisor may
// mark service ownership again between the IPC probe and this local read.
async fn read_task<T: Send + 'static>(
    manager: &Arc<AgentManager>,
    f: impl FnOnce(Arc<AgentManager>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let manager = manager.clone();
    tauri::async_runtime::spawn_blocking(move || f(manager)).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn agent_sessions(
    manager: State<'_, Arc<AgentManager>>,
) -> Result<Vec<AgentSession>, String> {
    let first = forward_agent::<crate::agent::AgentSessionPage>(&manager, "agent_sessions_page", json!({"offset":0})).await;
    if let Some(first) = first {
        let mut page = first?;
        let mut sessions = page.items;
        let mut offset = 0;
        while let Some(next) = page.next_offset {
            if next <= offset || next > 256 { return Err("Invalid service session pagination".into()); }
            offset = next;
            page = forward_agent(&manager, "agent_sessions_page", json!({"offset":offset})).await
                .ok_or("The provider owner changed while loading conversations. Try again.")??;
            sessions.extend(page.items);
        }
        let mut seen = std::collections::HashSet::new();
        sessions.retain(|session| seen.insert(session.id.clone()));
        sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        return Ok(sessions);
    }
    read_task(&manager, |manager| manager.list_summaries()).await
}
#[tauri::command]
pub async fn agent_session(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    from_message: Option<String>,
) -> Result<AgentSession, String> {
    if let Some(result) = forward_agent(&manager, "agent_session", json!({"id":id,"fromMessage":from_message})).await { return result; }
    read_task(&manager, move |manager| manager.get_for_chat(&id, from_message.as_deref())).await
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
    if let Some(result) = forward_agent(&manager, "agent_create", json!({"projectDirectory":project_directory,"profileAlias":profile_alias,"externalModelId":external_model_id})).await { return result; }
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
    if let Some(result) = forward_agent(&manager, "agent_configure", json!({"id":id,"profileAlias":profile_alias,"config":config,"projectDirectory":project_directory,"externalModelId":external_model_id})).await { return result; }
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
    if let Some(result) = forward_agent(&manager, "agent_delete", json!({"id":id})).await { return result; }
    task(&manager, move |manager| manager.delete(&id)).await
}
#[tauri::command]
pub async fn agent_rename(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    title: String,
) -> Result<AgentSession, String> {
    if let Some(result) = forward_agent(&manager, "agent_rename", json!({"id":id,"title":title})).await { return result; }
    task(&manager, move |manager| manager.rename(&id, title)).await
}
#[tauri::command]
pub async fn agent_external_models(
    manager: State<'_, Arc<AgentManager>>,
) -> Result<Vec<ExternalModel>, String> {
    if let Some(result) = forward_agent(&manager, "agent_external_models", json!({})).await { return result; }
    read_task(&manager, move |manager| manager.providers.list()).await
}
#[tauri::command]
pub async fn agent_save_external_model(
    manager: State<'_, Arc<AgentManager>>,
    model: ExternalModelInput,
) -> Result<ExternalModel, String> {
    if let Some(result) = forward_agent(&manager, "agent_save_external_model", json!({"model":model})).await { return result; }
    let _operation = manager.begin_local_operation()?;
    let saved = task(&manager, move |manager| manager.providers.save(model)).await?;
    manager.providers.refresh_metadata(&saved.id).await
}
#[tauri::command]
pub async fn agent_refresh_external_model(manager: State<'_, Arc<AgentManager>>, id: String) -> Result<ExternalModel, String> {
    if let Some(result) = forward_agent(&manager, "agent_refresh_external_model", json!({"id":id})).await { return result; }
    let _operation = manager.begin_local_operation()?;
    manager.providers.refresh_metadata(&id).await
}
#[tauri::command]
pub async fn agent_delete_external_model(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
) -> Result<(), String> {
    if let Some(result) = forward_agent(&manager, "agent_delete_external_model", json!({"id":id})).await { return result; }
    task(&manager, move |manager| manager.delete_external_model(&id)).await
}
#[tauri::command]
pub async fn agent_estimate(
    state: State<'_, CoreState>,
    manager: State<'_, Arc<AgentManager>>,
    id: Option<String>,
    draft: Option<AgentSession>,
) -> Result<AgentEstimate, String> {
    if let Some(result) = forward_agent(&manager, "agent_estimate", json!({"id":id,"draft":draft})).await { return result; }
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
    read_task(manager, move |manager| {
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
    if let Some(result) = forward_agent(&manager, "agent_skills", json!({"id":id,"draft":draft})).await { return result; }

    read_task(&manager, move |manager| {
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
    if let Some(result) = forward_agent(&manager, "agent_pending_approval", json!({"id":id})).await { return result; }
    manager.pending_approval(&id)
}
#[tauri::command]
pub async fn agent_cancel(manager: State<'_, Arc<AgentManager>>, id: String) -> Result<(), String> {
    if let Some(result) = forward_agent::<Value>(&manager, "agent_cancel", json!({"id":id})).await { return result.map(|_| ()); }
    manager.cancel(&id)
}
#[tauri::command]
pub async fn agent_approve(
    manager: State<'_, Arc<AgentManager>>,
    id: String,
    approval_id: String,
    allow: bool,
) -> Result<(), String> {
    if let Some(result) = forward_agent::<Value>(&manager, "agent_approve", json!({"id":id,"approvalId":approval_id,"allow":allow})).await { return result.map(|_| ()); }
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
    attachments: Option<Vec<crate::agent_attachments::AttachmentUpload>>,
) -> Result<String, String> {
    if let Some(result) = forward_agent(&manager, "agent_send", json!({"id":id,"text":text,"attachments":attachments})).await { return result; }
    send_from_client(Some(app), &state, &manager, id, text, attachments).await
}
pub async fn send_from_client(
    app: Option<tauri::AppHandle>,
    state: &CoreState,
    manager: &Arc<AgentManager>,
    id: String,
    text: String,
    attachments: Option<Vec<crate::agent_attachments::AttachmentUpload>>,
) -> Result<String, String> {
    let recorder = manager.clone();
    let failed_id = id.clone();
    let result = send_request(app, state, manager, id, text, attachments.unwrap_or_default()).await;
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
    app: Option<tauri::AppHandle>,
    state: &CoreState,
    manager: &Arc<AgentManager>,
    id: String,
    text: String,
    attachments: Vec<crate::agent_attachments::AttachmentUpload>,
) -> Result<String, String> {
    let _operation = if app.is_some() { Some(manager.begin_local_operation()?) } else { None };
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("hStudio is preparing to quit".into());
    }
    let session = manager.get(&id)?;
    if session.uses_image_profile() {
        if !state.is_runner_running() {
            return Err("Start the provider before generating an image.".into());
        }
        let manager = manager.clone();
        let core = state.clone();
        let selection = session.profile_alias;
        let size = session.config.image_size;
        return tauri::async_runtime::spawn_blocking(move || {
            let settings = core.settings_snapshot()?;
            let profile = crate::image_tasks::chat_profile(&settings, &selection)?;
            let model = crate::downloads::images::library_resolve(&settings, &profile.image_model_id)?;
            manager.send_image(app, id, text, core, selection, profile.api_alias.clone(), model, size, attachments)
        }).await.map_err(|error| error.to_string())?;
    }
    if let Some(external_id) = session.external_model_id.as_deref() {
        let mut model = manager.providers.get(external_id)?;
        if model.metadata.as_ref().and_then(|metadata| metadata.provider.as_ref()).is_none() {
            model = manager.providers.refresh_metadata(external_id).await?;
        }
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
        return send_with_files(manager, app, id, text, target, attachments).await;
    }
    let owner = state.clone();
    let alias = session.profile_alias.clone();
    let config = session.config.clone();
    // Header reads and validation stay outside the UI thread. Request targets
    // cannot be supplied by a model or arbitrary webview input.
    let (settings, profile, context, image_input, tool_calls) = tauri::async_runtime::spawn_blocking(move || {
        let settings = owner.settings_snapshot()?;
        let profile = settings.effective_profiles().into_iter().find(|p| p.enabled && p.api_alias == alias).ok_or("Enable this API profile in Model library first")?;
        if let Some(issue) = crate::boot_diagnostics::current_access(&owner.data_dir, &settings, Some(&alias), vec![])
            .issues.into_iter().find(|issue| issue.scope == crate::boot_diagnostics::BootScope::Models && issue.blocks_now) {
            return Err(issue.message);
        }
        let metadata = crate::gguf::read(std::path::Path::new(&profile.model_path)).ok();
        validate_reasoning(&config, metadata.as_ref())?;
        let context = library::profile_context_size(&profile, settings.context_size, metadata.as_ref().and_then(|m| m.context_length)).unwrap_or(0);
        let image_input = library::profile_image_input(&profile);
        let tool_calls = metadata.and_then(|metadata| metadata.capabilities.tool_calls);
        Ok::<_, String>((settings, profile, context, image_input, tool_calls))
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
    let mut target = AgentTarget::internal(endpoint, profile.api_alias, context);
    target.image_input = image_input;
    target.tool_calls = tool_calls;
    send_with_files(manager, app, id, text, target, attachments).await
}

async fn send_with_files(
    manager: &Arc<AgentManager>,
    app: Option<tauri::AppHandle>,
    id: String,
    text: String,
    target: AgentTarget,
    attachments: Vec<crate::agent_attachments::AttachmentUpload>,
) -> Result<String, String> {
    let manager = manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.send_with_attachments(app, id, text, target, attachments))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn choose_agent_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose a project or skills folder")
        .pick_folder(move |path| {
            let selected = path
                .and_then(|path| path.into_path().ok())
                .map(|path| path.to_string_lossy().into_owned());
            let _ = send.send(selected);
        });
    receive.await.map_err(|error| error.to_string())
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

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[tokio::test]
    async fn stopped_boot_provider_allows_passive_chat_inspection_without_starting_it() {
        let path = std::env::temp_dir().join(format!("h-studio-passive-agent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        let manager = Arc::new(AgentManager::new(&path).unwrap());
        let session = manager.create(String::new(), "profile".into()).unwrap();
        let settings = settings::Settings { runner_before_login: true, ..settings::Settings::default() };
        settings::save(&path.join("settings.json"), &settings).unwrap();
        manager.mark_service_owned();
        for command in ["agent_sessions_page", "agent_session", "agent_external_models", "agent_estimate", "agent_skills", "agent_pending_approval"] {
            assert!(forward_agent::<Value>(&manager, command, json!({})).await.is_none(), "{command}");
        }
        // Reconciliation can observe boot ownership between the probe and read.
        manager.mark_service_owned();
        let sessions = read_task(&manager, |manager| manager.list_summaries()).await.unwrap();
        assert_eq!(sessions[0].id, session.id);
        let saved = std::fs::read(path.join("agent/sessions").join(format!("{}.json", session.id))).unwrap();
        for command in ["agent_send", "agent_create", "agent_configure", "agent_delete", "agent_rename", "agent_save_external_model", "agent_delete_external_model", "agent_cancel", "agent_approve"] {
            let error = forward_agent::<Value>(&manager, command, json!({})).await.unwrap().unwrap_err();
            assert!(error.contains("provider service is unavailable"), "{command}: {error}");
        }
        assert_eq!(saved, std::fs::read(path.join("agent/sessions").join(format!("{}.json", session.id))).unwrap());
        assert!(!crate::service::daemon_available(&path));
        std::fs::remove_dir_all(path).unwrap();
    }
    #[tokio::test]
    async fn passive_chat_preserves_invalid_configuration_errors_and_reads_frozen_handoff_snapshots() {
        let path = std::env::temp_dir().join(format!("h-studio-passive-agent-error-{}", uuid::Uuid::new_v4()));
        let manager = Arc::new(AgentManager::new(&path).unwrap());
        std::fs::write(path.join("settings.json"), "invalid json").unwrap();
        assert!(forward_agent::<Value>(&manager, "agent_sessions_page", json!({})).await.unwrap().unwrap_err().contains("Settings file is invalid"));
        manager.prepare_service_handoff().unwrap();
        assert!(forward_agent::<Value>(&manager, "agent_sessions_page", json!({})).await.unwrap().unwrap_err().contains("Settings file is invalid"));
        settings::save(&path.join("settings.json"), &settings::Settings::default()).unwrap();
        for command in ["agent_sessions_page", "agent_session", "agent_external_models", "agent_estimate", "agent_skills", "agent_pending_approval"] {
            assert!(forward_agent::<Value>(&manager, command, json!({})).await.is_none(), "{command}");
        }
        assert!(manager.handoff_pending());
        assert!(forward_agent::<Value>(&manager, "agent_create", json!({})).await.unwrap().unwrap_err().contains("ownership is changing"));
        std::fs::remove_dir_all(path).unwrap();
    }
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
pub async fn integrations_list(manager: State<'_, Arc<AgentManager>>) -> Result<Vec<crate::integrations::Integration>,String> {
    if let Some(result)=forward_agent(&manager,"integrations_list",json!({})).await{return result;}
    read_task(&manager,|manager|manager.integrations.list()).await
}
#[tauri::command]
pub async fn integrations_save(manager: State<'_, Arc<AgentManager>>,integration:crate::integrations::IntegrationInput) -> Result<crate::integrations::Integration,String> {
    if let Some(result)=forward_agent(&manager,"integrations_save",json!({"integration":integration})).await{return result;}
    task(&manager,move |manager|manager.integrations.save(integration)).await
}
#[tauri::command]
pub async fn integrations_save_credentials(manager: State<'_, Arc<AgentManager>>,credentials:crate::integrations::IntegrationCredentialsInput) -> Result<crate::integrations::Integration,String> {
    if let Some(result)=forward_agent(&manager,"integrations_save_credentials",json!({"credentials":credentials})).await{return result;}
    task(&manager,move |manager|manager.integrations.save_credentials(credentials)).await
}
#[tauri::command]
pub async fn integrations_delete(manager: State<'_, Arc<AgentManager>>,id:String) -> Result<(),String> {
    if let Some(result)=forward_agent(&manager,"integrations_delete",json!({"id":id})).await{return result;}
    task(&manager,move |manager|manager.integrations.delete(&id)).await
}
#[tauri::command]
pub async fn integrations_check(manager: State<'_, Arc<AgentManager>>,id:String,reconnect:Option<bool>) -> Result<crate::integrations::Integration,String> {
    if let Some(result)=forward_agent(&manager,"integrations_check",json!({"id":id,"reconnect":reconnect})).await{return result;}
    let _operation=manager.begin_local_operation()?;
    let (_cancel,mut receiver)=tokio::sync::watch::channel(false);
    if reconnect == Some(false) { manager.interruptible_read(manager.integrations.probe(&id,&mut receiver), "Integration check cancelled").await }
    else { manager.integrations.check(&id,&mut receiver).await }
}
#[tauri::command]
pub async fn integrations_authenticate(manager: State<'_, Arc<AgentManager>>,id:String,client_id:Option<String>) -> Result<Value,String> {
    if let Some(result)=forward_agent(&manager,"integrations_authenticate",json!({"id":id,"clientId":client_id})).await{return result;}
    let _operation=manager.begin_local_operation()?;
    crate::integration_auth::start(manager.inner().clone(),id,client_id).await
}
#[tauri::command]
pub async fn integrations_search_catalog(manager: State<'_, Arc<AgentManager>>,query:String,cursor:Option<String>) -> Result<Value,String> {
    if let Some(result)=forward_agent(&manager,"integrations_search_catalog",json!({"query":query,"cursor":cursor})).await{return result;}
    let _operation=manager.begin_local_operation()?;
    let (_tx,mut cancel)=tokio::sync::watch::channel(false);
    let page=crate::integration_catalog::search(&query,cursor.as_deref(),&mut cancel).await?;
    if let Some(entries)=page["entries"].as_array(){manager.integrations.remember_catalog(entries)?;}
    Ok(page)
}
#[tauri::command]
pub async fn integration_skills(manager: State<'_,Arc<AgentManager>>)->Result<Value,String>{
    if let Some(result)=forward_agent(&manager,"integration_skills",json!({})).await{return result;}
    read_task(&manager,|manager|crate::integration_skills::list(&manager)).await
}
#[tauri::command]
pub async fn integration_import_skill(manager: State<'_,Arc<AgentManager>>,path:String)->Result<Value,String>{
    if let Some(result)=forward_agent(&manager,"integration_import_skill",json!({"path":path})).await{return result;}
    task(&manager,move|manager|{crate::integration_skills::import(manager.data_dir(),std::path::Path::new(&path))?;crate::integration_skills::list(&manager)}).await
}
#[tauri::command]
pub async fn integration_delete_skill(manager: State<'_,Arc<AgentManager>>,id:String)->Result<(),String>{
    if let Some(result)=forward_agent(&manager,"integration_delete_skill",json!({"id":id})).await{return result;}
    task(&manager,move|manager|crate::integration_skills::delete(&manager,&id)).await
}
#[tauri::command]
pub async fn integration_catalog_entry(manager: State<'_,Arc<AgentManager>>,id:String)->Result<Value,String>{
    if let Some(result)=forward_agent(&manager,"integration_catalog_entry",json!({"id":id})).await{return result;}
    read_task(&manager,move |manager|manager.integrations.catalog_entry(&id)).await
}

#[tauri::command]
pub async fn agent_read_artifact(manager: State<'_, Arc<AgentManager>>,id:String)->Result<crate::agent_images::ArtifactData,String> {
    if let Some(result)=forward_agent(&manager,"agent_read_artifact",json!({"id":id})).await{return result;}
    read_task(&manager,move|manager|crate::agent_images::read_artifact(manager.data_dir(),&id)).await
}


#[tauri::command]
pub async fn agent_save_artifact(
    manager: State<'_, Arc<AgentManager>>,
    app: tauri::AppHandle,
    id: String,
) -> Result<bool, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use tauri_plugin_dialog::DialogExt;

    let (name, bytes) = if let Some(result) =
        forward_agent::<crate::agent_images::ArtifactData>(&manager, "agent_read_artifact", json!({"id":id})).await
    {
        let artifact = result?;
        let bytes = STANDARD.decode(artifact.data_base64).map_err(|_| "Cannot read the attachment")?;
        (artifact.file_name, bytes)
    } else {
        let (artifact, bytes) = read_task(&manager, move |manager| {
            crate::agent_images::read_artifact_bytes(manager.data_dir(), &id, None)
        }).await?;
        (artifact.file_name, bytes)
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Save attachment").set_file_name(name).save_file(move |file| {
        let _ = send.send(file);
    });
    let Some(path) = receive.await.map_err(|error| error.to_string())? else { return Ok(false) };
    let path = path.into_path().map_err(|error| error.to_string())?;
    tokio::fs::write(path, bytes).await.map_err(|error| format!("Cannot save the attachment: {error}"))?;
    Ok(true)
}
