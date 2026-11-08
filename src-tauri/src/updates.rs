//! Signed native updates. Source runs never contact a distribution server.
use crate::{agent_commands, CoreState};
use serde::Serialize;
use std::{sync::{atomic::Ordering, Mutex}, time::Duration};
use tauri::State;
use tauri_plugin_updater::{Update, UpdaterExt};
use reqwest::header::{HeaderValue, AUTHORIZATION};

// Deliberately separate from GITHUB_TOKEN and from serialized Tauri config.
// A distributed build credential is extractable; scope it to this repository.
fn github_authorization(repo: &str) -> Option<HeaderValue> {
    repository_authorization(repo,
        option_env!("H_STUDIO_UPDATE_REPOSITORY").unwrap_or("hammon5tl/h-studio"),
        option_env!("H_STUDIO_UPDATE_TOKEN"))
}
fn repository_authorization(repo: &str, permitted_repo: &str, token: Option<&str>) -> Option<HeaderValue> {
    if !valid_repository(permitted_repo) || !repo.eq_ignore_ascii_case(permitted_repo) { return None; }
    let token = token?.trim();
    if token.is_empty() { return None; }
    let mut value = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}
fn needs_github_auth(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 401 | 403 | 404)
}
fn update_builder(app: &tauri::AppHandle) -> tauri_plugin_updater::UpdaterBuilder {
    app.updater_builder()
        .timeout(Duration::from_secs(20))
        .configure_client(|client| client.https_only(true))
        .version_comparator(|current, release| newer_release(&current.to_string(), &release.version.to_string()))
}

async fn check_github_manifest(app: &tauri::AppHandle, repo: &str, manifest: url::Url) -> Result<Option<Update>, String> {
    // Always try public access first, including in old builds with revoked tokens.
    let builder = || update_builder(app)
        .endpoints(vec![manifest.clone()])?
        .header("Accept", "application/octet-stream")?
        .build();
    let result = builder().map_err(|error| error.to_string())?.check().await;
    match (result, github_authorization(repo)) {
        (Ok(update), _) => Ok(update),
        (Err(error), None) => Err(error.to_string()),
        (Err(_), Some(authorization)) => update_builder(app)
            .endpoints(vec![manifest]).map_err(|error| error.to_string())?
            .header("Accept", "application/octet-stream").map_err(|error| error.to_string())?
            .header(AUTHORIZATION, authorization).map_err(|_| "Invalid update authorization")?
            .build().map_err(|error| error.to_string())?.check().await.map_err(|error| error.to_string()),
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    enabled: bool,
    packaged: bool,
    repository: Option<String>,
    phase: String,
    version: Option<String>,
    notes: Option<String>,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    error: Option<String>,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<UpdateStatus>,
    update: tokio::sync::Mutex<Option<Update>>,
    downloaded: tokio::sync::Mutex<Option<Vec<u8>>>,
    operation: tokio::sync::Mutex<()>,
}

fn secure_url(url: &url::Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some()
        && url.username().is_empty() && url.password().is_none()
}

fn newer_release(current: &str, offered: &str) -> bool {
    match (semver::Version::parse(current.trim_start_matches('v')), semver::Version::parse(offered.trim_start_matches('v'))) {
        (Ok(current), Ok(offered)) => offered > current && offered.pre.is_empty(),
        _ => false,
    }
}

fn packaged() -> bool {
    if cfg!(debug_assertions) || tauri::utils::platform::bundle_type().is_none() { return false; }
    #[cfg(target_os = "macos")]
    {
        // Tauri defaults to App on macOS even for a bare `cargo run --release`.
        let Ok(exe) = std::env::current_exe() else { return false; };
        let Some(macos) = exe.parent() else { return false; };
        let Some(contents) = macos.parent() else { return false; };
        let Some(bundle) = contents.parent() else { return false; };
        if macos.file_name().is_none_or(|name| name != "MacOS")
            || contents.file_name().is_none_or(|name| name != "Contents")
            || bundle.extension().is_none_or(|ext| ext != "app") { return false; }
    }
    true
}
fn repository(app: &tauri::AppHandle) -> Option<String> {
    if app.config().plugins.0.get("updater").and_then(|config| config.get("endpoints")).and_then(|value| value.as_array()).is_some_and(|values| !values.is_empty()) { return None; }
    let value = app.config().plugins.0.get("appUpdates")?.get("repository")?.as_str()?;
    valid_repository(value).then(|| value.to_owned())
}
fn valid_repository(value: &str) -> bool {
    let parts = value.split('/').collect::<Vec<_>>();
    parts.len() == 2 && parts.iter().all(|part| !part.is_empty() && *part != "." && *part != ".." && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)))
}
fn enabled(app: &tauri::AppHandle) -> bool {
    if !packaged() { return false; }
    let Some(value) = app.config().plugins.0.get("updater") else { return false; };
    let Ok(config) = serde_json::from_value::<tauri_plugin_updater::Config>(value.clone()) else { return false; };
    !config.pubkey.trim().is_empty() && (!config.endpoints.is_empty() || repository(app).is_some())
        && config.endpoints.iter().all(secure_url)
        && config.require_signed_version && !config.allow_downgrades
        && !config.dangerous_insecure_transport_protocol
        && !config.dangerous_accept_invalid_certs
        && !config.dangerous_accept_invalid_hostnames
}

impl Updates {
    fn snapshot(&self, app: &tauri::AppHandle) -> Result<UpdateStatus, String> {
        let mut result = self.status.lock().map_err(|_| "Update state unavailable")?.clone();
        result.enabled = enabled(app);
        result.packaged = packaged();
        result.repository = repository(app);
        Ok(result)
    }
    fn change(&self, f: impl FnOnce(&mut UpdateStatus)) {
        if let Ok(mut status) = self.status.lock() { f(&mut status); }
    }
    fn failed(&self, error: &str) {
        self.change(|status| { status.phase = "error".into(); status.error = Some(error.into()); });
    }
    fn ready_with_error(&self, error: &str) {
        self.change(|status| { status.phase = "ready".into(); status.error = Some(error.into()); });
    }
}

// Move the download into the installer worker and back; a rejected OS prompt
// must not cause a second download or a second full-size copy in RAM.
fn install_with_buffer<T>(bytes: Vec<u8>, install: impl FnOnce(&[u8]) -> Result<T, String>) -> (Result<T, String>, Vec<u8>) {
    let result = install(&bytes);
    (result, bytes)
}

#[tauri::command]
pub fn app_update_status(app: tauri::AppHandle, updates: State<'_, Updates>) -> Result<UpdateStatus, String> {
    updates.snapshot(&app)
}

#[tauri::command]
pub async fn check_app_update(app: tauri::AppHandle, updates: State<'_, Updates>) -> Result<UpdateStatus, String> {
    if !enabled(&app) { return updates.snapshot(&app); }
    let Ok(_operation) = updates.operation.try_lock() else { return updates.snapshot(&app); };
    if updates.downloaded.lock().await.is_some() { return updates.snapshot(&app); }
    let result = async {
        let config = app.config().plugins.0.get("updater").cloned().ok_or("Update configuration unavailable")?;
        let uses_github = config.get("endpoints").and_then(|v| v.as_array()).is_none_or(|values| values.is_empty());
        let repo = repository(&app);
        let mut update = if uses_github {
            let repo = repo.as_ref().ok_or("Update repository unavailable")?;
            let manifest = github_manifest(repo).await?;
            let Some(manifest) = manifest else {
                *updates.update.lock().await = None;
                updates.change(|status| { status.phase = "idle".into(); status.version = None; status.error = None; });
                return Ok(());
            };
            check_github_manifest(&app, repo, manifest).await?
        } else {
            update_builder(&app).build().map_err(|e| e.to_string())?
                .check().await.map_err(|e| e.to_string())?
        };
        if let Some(update) = &mut update {
            if !secure_url(&update.download_url) { return Err("The update download must use HTTPS without embedded credentials.".into()); }
            if uses_github && !github_asset_url(&update.download_url, repo.as_deref().unwrap_or_default()) {
                return Err("The update manifest points outside this repository's GitHub release assets.".into());
            }
            update.timeout = Some(Duration::from_secs(3600));
        }
        updates.change(|status| {
            status.phase = if update.is_some() { "available" } else { "idle" }.into();
            status.version = update.as_ref().map(|u| u.version.clone());
            status.notes = update.as_ref().and_then(|u| u.body.clone());
            status.error = None;
        });
        *updates.update.lock().await = update;
        Ok::<(), String>(())
    }.await;
    if let Err(error) = result { updates.failed(&error); }
    updates.snapshot(&app)
}

fn github_asset_url(url: &url::Url, repo: &str) -> bool {
    let prefix = format!("/repos/{}/releases/assets/", repo.to_ascii_lowercase());
    secure_url(url) && url.host_str() == Some("api.github.com") && url.port_or_known_default() == Some(443)
        && url.query().is_none() && url.fragment().is_none()
        && url.path().to_ascii_lowercase().strip_prefix(&prefix).is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
}
async fn github_manifest(repo: &str) -> Result<Option<url::Url>, String> {
    let client = reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(20)).user_agent(concat!("hStudio/", env!("CARGO_PKG_VERSION"))).build().map_err(|_| "Cannot create update client")?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let response = github_release_response(&client, &url, github_authorization(repo)).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    if response.status() == reqwest::StatusCode::FORBIDDEN { return Err("The update server is temporarily unavailable. Try again later.".into()); }
    if !response.status().is_success() { return Err(format!("GitHub update check failed (HTTP {})", response.status().as_u16())); }
    if response.content_length().is_some_and(|length| length > 1024 * 1024) { return Err("GitHub release metadata is too large".into()); }
    let release: serde_json::Value = response.json().await.map_err(|_| "Cannot read GitHub release metadata")?;
    if release["draft"].as_bool().unwrap_or(true) || release["prerelease"].as_bool().unwrap_or(true) { return Ok(None); }
    let Some(asset) = release["assets"].as_array().and_then(|assets| assets.iter().find(|asset| asset["name"] == "latest.json")) else { return Ok(None); };
    let url = url::Url::parse(asset["url"].as_str().ok_or("Update manifest address is missing")?).map_err(|_| "Invalid update manifest address")?;
    if !github_asset_url(&url, repo) { return Err("Unexpected GitHub update manifest address".into()); }
    Ok(Some(url))
}

async fn github_release_response(client: &reqwest::Client, url: &str, authorization: Option<HeaderValue>) -> Result<reqwest::Response, String> {
    let request = || client.get(url).header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    let response = request().send().await.map_err(|_| "Cannot reach GitHub to check app updates")?;
    if needs_github_auth(response.status()) {
        if let Some(authorization) = authorization {
            return request().header(AUTHORIZATION, authorization).send().await
                .map_err(|_| "Cannot reach GitHub to check app updates".into());
        }
    }
    Ok(response)
}

fn update_auth_failure(error: &tauri_plugin_updater::Error) -> bool {
    match error {
        tauri_plugin_updater::Error::Network(message) => [401, 403, 404].iter()
            .any(|code| message.starts_with(&format!("Download request failed with status: {code} "))),
        tauri_plugin_updater::Error::Reqwest(error) => error.status().is_some_and(needs_github_auth),
        _ => false,
    }
}

#[tauri::command]
pub async fn download_app_update(app: tauri::AppHandle, updates: State<'_, Updates>) -> Result<UpdateStatus, String> {
    if !enabled(&app) { return Err("Updates are available in configured release builds.".into()); }
    let _operation = updates.operation.try_lock().map_err(|_| "An update operation is already in progress")?;
    let mut update = updates.update.lock().await.clone().ok_or("Check for an update first")?;
    updates.change(|status| { status.phase = "downloading".into(); status.error = None; status.downloaded_bytes = 0; status.total_bytes = None; });
    let repo = repository(&app);
    let github = repo.as_deref().is_some_and(|repo| github_asset_url(&update.download_url, repo));
    let authorization = if github {
        update.headers.remove(AUTHORIZATION).or_else(|| github_authorization(repo.as_deref().unwrap_or_default()))
    } else { None };
    let progress = |length, total| updates.change(|status| {
        status.downloaded_bytes = status.downloaded_bytes.saturating_add(length as u64);
        status.total_bytes = total;
    });
    let mut result = update.download(progress, || {}).await;
    if result.as_ref().is_err_and(update_auth_failure) {
        if let Some(authorization) = authorization {
            update.headers.insert(AUTHORIZATION, authorization);
            updates.change(|status| { status.downloaded_bytes = 0; status.total_bytes = None; });
            result = update.download(progress, || {}).await;
        }
    }
    match result {
        Ok(bytes) => {
            // download() verifies the signature AND its signed version before this is retained.
            *updates.downloaded.lock().await = Some(bytes);
            updates.change(|status| status.phase = "ready".into());
        }
        Err(error) => updates.failed(&format!("Could not download and verify the update: {error}")),
    }
    updates.snapshot(&app)
}

#[tauri::command]
pub async fn install_app_update(app: tauri::AppHandle, updates: State<'_, Updates>, core: State<'_, CoreState>) -> Result<UpdateStatus, String> {
    if !enabled(&app) { return Err("Updates are available in configured release builds.".into()); }
    let _operation = updates.operation.try_lock().map_err(|_| "An update operation is already in progress")?;
    let update = updates.update.lock().await.clone().ok_or("Check for an update first")?;
    let mut downloaded = updates.downloaded.lock().await;
    let bytes = downloaded.as_ref().ok_or("Download and verify the update before installing")?;
    update.verify(bytes).map_err(|error| format!("Update verification failed: {error}"))?;
    let state = core.inner().clone();
    let _settings_operation = state.gui_save_gate.lock().await;
    state.gui_exit_state.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "hStudio is already preparing to close")?;
    state.gui_launch_start_pending.store(false, Ordering::Release);
    updates.change(|status| { status.phase = "installing".into(); status.error = None; });
    // The confirmation in the app explains the interruption before this command is invoked.
    // Use the normal authenticated provider stop; never disable/remove its boot service.
    let prepare = async {
        agent_commands::prepare_close(&app).await?;
        state.downloads.prepare_close().await?;
        state.acceleration.prepare_close().await?;
        crate::service::shutdown_owner(state.clone()).await?;
        if crate::service::system_status(&state.data_dir).await.active {
            return Err("The provider service has not stopped yet. Wait for it to stop, then try the update again.".into());
        }
        Ok::<(), String>(())
    }.await;
    if let Err(error) = prepare {
        agent_commands::cancel_close(&app);
        state.downloads.cancel_close();
        state.gui_exit_state.store(0, Ordering::Release);
        updates.ready_with_error(&format!("Could not prepare the update: {error}"));
        return updates.snapshot(&app);
    }
    state.gui_exit_state.store(2, Ordering::Release);
    let bytes = downloaded.take().ok_or("Downloaded update is unavailable")?;
    drop(downloaded);
    let install = tauri::async_runtime::spawn_blocking(move || {
        // The official installer chooses NSIS, .app, .deb or AppImage for the current bundle.
        // Windows exits after launching the installer; other platforms return then relaunch.
        install_with_buffer(bytes, |bytes| update.install(bytes).map_err(|error| error.to_string()))
    }).await;
    match install {
        Ok((Ok(()), _)) => {
            #[cfg(target_os = "macos")]
            if let Err(error) = crate::mac_install::record_updater_restart() {
                eprintln!("hStudio installer restart: {error}");
            }
            app.restart()
        },
        result => {
            agent_commands::cancel_close(&app);
            state.downloads.cancel_close();
            state.gui_exit_state.store(0, Ordering::Release);
            match result {
                Ok((Err(error), bytes)) => {
                    *updates.downloaded.lock().await = Some(bytes);
                    updates.ready_with_error(&format!("Could not install the update: {error}. The provider is stopped; you can start it again."));
                }
                Err(error) => updates.failed(&format!("The installer could not finish: {error}. The provider is stopped; you can start it again.")),
                Ok((Ok(()), _)) => unreachable!(),
            }
        }
    }
    updates.snapshot(&app)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_authorization_is_repository_scoped_and_redacted() {
        let header = repository_authorization("OWNER/repo", "owner/repo", Some("test-read-token")).unwrap();
        assert_eq!(header.to_str().unwrap(), "Bearer test-read-token");
        assert!(header.is_sensitive());
        assert!(!format!("{header:?}").contains("test-read-token"));
        assert!(repository_authorization("other/repo", "owner/repo", Some("secret")).is_none());
        assert!(repository_authorization("owner/repo", "owner/repo", None).is_none());
        assert!(repository_authorization("owner/repo", "owner/repo", Some("  ")).is_none());
        assert!(repository_authorization("owner/repo", "owner/repo", Some("bad\r\nheader")).is_none());
    }
    #[tokio::test]
    async fn release_discovery_prefers_public_access_and_authenticates_only_when_needed() {
        use axum::{http::{HeaderMap, StatusCode}, routing::get, Router};
        use std::sync::Arc;
        for (anonymous, authorized, token, expected, request_count) in [
            (200, 401, Some("revoked"), 200, 1),
            (200, 200, None, 200, 1),
            (404, 200, Some("private-read-token"), 200, 2),
            (403, 200, Some("private-read-token"), 200, 2),
            (404, 401, Some("revoked"), 401, 2),
            (404, 200, None, 404, 1),
            (500, 200, Some("private-read-token"), 500, 1),
        ] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let history = calls.clone();
            let router = Router::new().route("/latest", get(move |headers: HeaderMap| {
                let value = headers.get(AUTHORIZATION).cloned();
                let code = if value.is_some() { authorized } else { anonymous };
                history.lock().unwrap().push(value);
                async move { StatusCode::from_u16(code).unwrap() }
            }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); });
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let authorization = repository_authorization("owner/repo", "owner/repo", token);
            let response = github_release_response(&client, &format!("http://{address}/latest"), authorization.clone()).await.unwrap();
            assert_eq!(response.status().as_u16(), expected);
            let history = calls.lock().unwrap();
            assert_eq!(history.len(), request_count);
            assert!(history[0].is_none(), "Public requests must never contain a token");
            if request_count == 2 { assert_eq!(history[1], authorization); }
            server.abort();
        }
    }
    #[test]
    fn download_auth_retry_is_limited_to_access_errors() {
        for code in [401, 403, 404] {
            assert!(update_auth_failure(&tauri_plugin_updater::Error::Network(
                format!("Download request failed with status: {code} Test"))));
        }
        for code in [429, 500, 503] {
            assert!(!update_auth_failure(&tauri_plugin_updater::Error::Network(
                format!("Download request failed with status: {code} Test"))));
        }
        assert!(!update_auth_failure(&tauri_plugin_updater::Error::Network("Signature verification failed".into())));
    }
    #[test]
    fn failed_install_keeps_the_verified_buffer_without_copying() {
        let payload = vec![1, 2, 3, 4];
        let pointer = payload.as_ptr();
        let (result, retained) = install_with_buffer(payload, |_| Err::<(), _>("OS approval cancelled".into()));
        assert!(result.is_err());
        assert_eq!(retained, vec![1, 2, 3, 4]);
        assert_eq!(retained.as_ptr(), pointer);
        let (result, retained_again) = install_with_buffer(retained, |_| Ok(()));
        assert!(result.is_ok());
        assert_eq!(retained_again.as_ptr(), pointer);
    }
    #[test]
    fn update_comparison_never_downgrades_or_offers_prereleases() {
        assert!(newer_release("0.1.2", "v0.1.10"));
        assert!(!newer_release("0.1.2", "0.1.2"));
        assert!(!newer_release("0.1.2", "0.1.1"));
        assert!(!newer_release("0.1.2", "1.0.0-beta.1"));
        assert!(!newer_release("0.1.2", "latest"));
    }
    #[test]
    fn update_addresses_require_https_and_no_embedded_auth() {
        for value in ["http://example.com/latest.json", "https://user:token@example.com/update", "file:///tmp/update"] {
            assert!(!secure_url(&url::Url::parse(value).unwrap()));
        }
        assert!(secure_url(&url::Url::parse("https://example.com/latest.json").unwrap()));
    }
    #[test]
    fn update_assets_never_target_another_host_or_repository() {
        for value in ["https://evil.test/repos/owner/repo/releases/assets/1", "https://api.github.com/repos/other/repo/releases/assets/1", "https://api.github.com/repos/owner/repo/releases/assets/1?token=secret", "https://api.github.com/repos/owner/repo/releases/assets/../other"] {
            assert!(!github_asset_url(&url::Url::parse(value).unwrap(), "owner/repo"));
        }
        assert!(github_asset_url(&url::Url::parse("https://api.github.com/repos/owner/repo/releases/assets/1").unwrap(), "owner/repo"));
        assert!(!valid_repository("../repo"));
        assert!(!valid_repository("owner/repo/extra"));
        assert!(valid_repository("hammon5tl/h-studio"));
    }
    #[test]
    fn development_builds_do_not_enable_update_network_requests() {
        if cfg!(debug_assertions) { assert!(!packaged()); }
    }
    #[test]
    #[ignore = "Requires a temporary artifact signed by the protected release key"]
    fn configured_release_key_verifies_signed_artifact_and_version() {
        use base64::Engine;
        let root = std::path::PathBuf::from(std::env::var("H_STUDIO_UPDATE_SMOKE_DIRECTORY").expect("Temporary signature smoke directory"));
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let public = base64::engine::general_purpose::STANDARD.decode(config["plugins"]["updater"]["pubkey"].as_str().unwrap()).unwrap();
        let signature = base64::engine::general_purpose::STANDARD.decode(std::fs::read_to_string(root.join("payload.sig")).unwrap().trim()).unwrap();
        let public = minisign_verify::PublicKey::decode(std::str::from_utf8(&public).unwrap()).unwrap();
        let signature = minisign_verify::Signature::decode(std::str::from_utf8(&signature).unwrap()).unwrap();
        let bytes = std::fs::read(root.join("payload")).unwrap();
        public.verify(&bytes, &signature, true).unwrap();
        let mut tampered = bytes;
        tampered.push(0);
        assert!(public.verify(&tampered, &signature, true).is_err());
        assert!(signature.trusted_comment().split('\t').any(|field| field == concat!("version:", env!("CARGO_PKG_VERSION"))));
    }
}
