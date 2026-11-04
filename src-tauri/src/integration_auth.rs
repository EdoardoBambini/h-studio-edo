//! Desktop-initiated OAuth sign-in for MCP. The SDK validates discovery,
//! PKCE/state/issuer and refresh; credentials remain in the private host store.
use crate::agent::AgentManager;
use async_trait::async_trait;
use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, CredentialRefreshGuard, CredentialStore,
    OAuthState, StoredCredentials,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::sync::watch;
use uuid::Uuid;

const MAX_AUTH_BYTES: u64 = 128 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(300);
static STORE_GATE: Mutex<()> = Mutex::new(());
type Pending = Mutex<HashMap<PathBuf, watch::Sender<bool>>>;
static PENDING: OnceLock<Pending> = OnceLock::new();
fn pending() -> &'static Pending {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    url: String,
    epoch: String,
    credentials: Option<StoredCredentials>,
}
#[derive(Clone)]
struct FileStore {
    directory: PathBuf,
    id: String,
    url: String,
    epoch: String,
}
fn path(directory: &Path, id: &str) -> Result<PathBuf, String> {
    Uuid::parse_str(id).map_err(|_| "Invalid integration identity")?;
    Ok(directory.join("oauth").join(format!("{id}.json")))
}
fn lock_store(directory: &Path) -> Result<fs::File, String> {
    let folder = directory.join("oauth");
    crate::agent_providers::private_directory(&folder)?;
    let lock = folder.join(".lock");
    if fs::symlink_metadata(&lock).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Invalid OAuth storage lock".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(lock)
        .map_err(|_| "Cannot lock OAuth storage")?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| "Cannot lock OAuth storage")?;
    Ok(file)
}
fn current_connection(directory: &Path, id: &str, url: &str) -> Result<bool, String> {
    let file = directory.join("connections.json");
    let meta =
        fs::symlink_metadata(&file).map_err(|_| "Integration configuration is unavailable")?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return Err("Invalid integration configuration".into());
    }
    let connections: Value = serde_json::from_slice(
        &fs::read(file).map_err(|_| "Cannot read integration configuration")?,
    )
    .map_err(|_| "Invalid integration configuration")?;
    Ok(connections.as_array().is_some_and(|rows| {
        rows.iter().any(|item| {
            item["id"] == id
                && item["url"] == url
                && item["enabled"] == true
                && item["transport"] != "stdio"
        })
    }))
}
fn read_record(file: &Path) -> Result<Option<Record>, String> {
    let meta = match fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Cannot inspect OAuth credentials".into()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_AUTH_BYTES {
        return Err("Invalid OAuth credentials storage".into());
    }
    crate::agent_providers::protect_path(file, false)?;
    serde_json::from_slice(&fs::read(file).map_err(|_| "Cannot read OAuth credentials")?)
        .map(Some)
        .map_err(|_| "OAuth credentials could not be read; reconnect this integration".into())
}
fn write_record(file: &Path, record: &Record) -> Result<(), String> {
    let bytes = serde_json::to_vec(record).map_err(|_| "Cannot serialize OAuth credentials")?;
    if bytes.len() > MAX_AUTH_BYTES as usize {
        return Err("OAuth credentials exceed their storage limit".into());
    }
    let folder = file.parent().ok_or("Invalid OAuth storage")?;
    let temp = folder.join(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut output = options
            .open(&temp)
            .map_err(|_| "Cannot write OAuth credentials")?;
        crate::agent_providers::protect_path(&temp, false)?;
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|_| "Cannot save OAuth credentials")?;
        fs::rename(&temp, file).map_err(|_| "Cannot replace OAuth credentials".to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
impl FileStore {
    fn valid(&self, record: &Record) -> Result<bool, String> {
        Ok(record.epoch == self.epoch
            && record.url == self.url
            && current_connection(&self.directory, &self.id, &self.url)?)
    }
    fn is_current(&self) -> bool {
        let Ok(_gate) = STORE_GATE.lock() else {
            return false;
        };
        let Ok(_lock) = lock_store(&self.directory) else {
            return false;
        };
        path(&self.directory, &self.id)
            .ok()
            .and_then(|file| read_record(&file).ok().flatten())
            .is_some_and(|record| self.valid(&record).unwrap_or(false))
    }
}
struct RefreshLock(fs::File);
impl Drop for RefreshLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.0);
    }
}
#[async_trait]
impl CredentialStore for FileStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let _gate = STORE_GATE
            .lock()
            .map_err(|_| AuthError::CredentialStoreError("OAuth storage unavailable".into()))?;
        let _lock = lock_store(&self.directory).map_err(AuthError::CredentialStoreError)?;
        let record =
            read_record(&path(&self.directory, &self.id).map_err(AuthError::CredentialStoreError)?)
                .map_err(AuthError::CredentialStoreError)?;
        match record {
            Some(record)
                if self
                    .valid(&record)
                    .map_err(AuthError::CredentialStoreError)? =>
            {
                Ok(record.credentials)
            }
            _ => Err(AuthError::CredentialStoreError(
                "This sign-in is no longer current".into(),
            )),
        }
    }
    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let _gate = STORE_GATE
            .lock()
            .map_err(|_| AuthError::CredentialStoreError("OAuth storage unavailable".into()))?;
        let _lock = lock_store(&self.directory).map_err(AuthError::CredentialStoreError)?;
        let file = path(&self.directory, &self.id).map_err(AuthError::CredentialStoreError)?;
        let record = read_record(&file)
            .map_err(AuthError::CredentialStoreError)?
            .ok_or_else(|| AuthError::CredentialStoreError("This sign-in was cancelled".into()))?;
        if !self
            .valid(&record)
            .map_err(AuthError::CredentialStoreError)?
        {
            return Err(AuthError::CredentialStoreError(
                "This sign-in is no longer current".into(),
            ));
        }
        write_record(
            &file,
            &Record {
                credentials: Some(credentials),
                ..record
            },
        )
        .map_err(AuthError::CredentialStoreError)
    }
    async fn clear(&self) -> Result<(), AuthError> {
        let _gate = STORE_GATE
            .lock()
            .map_err(|_| AuthError::CredentialStoreError("OAuth storage unavailable".into()))?;
        let _lock = lock_store(&self.directory).map_err(AuthError::CredentialStoreError)?;
        let file = path(&self.directory, &self.id).map_err(AuthError::CredentialStoreError)?;
        if let Some(record) = read_record(&file).map_err(AuthError::CredentialStoreError)? {
            if self
                .valid(&record)
                .map_err(AuthError::CredentialStoreError)?
            {
                write_record(
                    &file,
                    &Record {
                        credentials: None,
                        ..record
                    },
                )
                .map_err(AuthError::CredentialStoreError)?;
            }
        }
        Ok(())
    }
    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let directory = self.directory.clone();
        let id = self.id.clone();
        let lock = tokio::task::spawn_blocking(move || {
            let folder = directory.join("oauth");
            crate::agent_providers::private_directory(&folder)?;
            let file = folder.join(format!("{id}.refresh"));
            if fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("Invalid OAuth refresh lock".to_string());
            }
            let mut options = fs::OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options
                .open(&file)
                .map_err(|_| "Cannot open OAuth refresh lock")?;
            fs2::FileExt::lock_exclusive(&file).map_err(|_| "Cannot lock OAuth refresh")?;
            Ok::<_, String>(RefreshLock(file))
        })
        .await
        .map_err(|_| AuthError::CredentialStoreError("OAuth refresh unavailable".into()))?
        .map_err(AuthError::CredentialStoreError)?;
        Ok(Some(CredentialRefreshGuard::new(lock)))
    }
}

/// Invalidate interactive callbacks while keeping completed authorization grants.
/// Serialize with token refresh so the latest rotated refresh token is retained.
pub(crate) fn invalidate_pending(directory: &Path, id: &str) -> Result<(), String> {
    let file = path(directory, id)?;
    if let Ok(mut pending) = pending().lock() {
        if let Some(cancel) = pending.remove(&file) { let _ = cancel.send(true); }
    }
    if read_record(&file)?.is_none() { return Ok(()); }
    let _access = access_lock(directory, id)?;
    let _gate = STORE_GATE.lock().map_err(|_| "OAuth storage unavailable")?;
    let _lock = lock_store(directory)?;
    if let Some(mut record) = read_record(&file)? {
        record.epoch = Uuid::new_v4().to_string();
        write_record(&file, &record)?;
    }
    Ok(())
}
fn access_lock(directory: &Path, id: &str) -> Result<RefreshLock, String> {
    path(directory, id)?;
    let folder = directory.join("oauth");
    crate::agent_providers::private_directory(&folder)?;
    let file = folder.join(format!("{id}.access"));
    if fs::symlink_metadata(&file).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("Invalid OAuth access lock".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let file = options.open(file).map_err(|_| "Cannot open OAuth access lock")?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| "Cannot lock OAuth access")?;
    Ok(RefreshLock(file))
}
pub(crate) fn clear(directory: &Path, id: &str) -> Result<(), String> {
    let file = path(directory, id)?;
    if let Ok(mut pending) = pending().lock() {
        if let Some(cancel) = pending.remove(&file) {
            let _ = cancel.send(true);
        }
    }
    let _gate = STORE_GATE.lock().map_err(|_| "OAuth storage unavailable")?;
    let _lock = lock_store(directory)?;
    match fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Cannot remove OAuth credentials".into()),
    }
}

/// Stop interactive listeners during desktop/service ownership changes without
/// revoking completed grants, which the new provider owner can keep using.
pub(crate) fn cancel_pending(directory: &Path) {
    let prefix = directory.join("oauth");
    if let Ok(mut pending) = pending().lock() {
        pending.retain(|file, cancel| {
            if file.starts_with(&prefix) {
                let _ = cancel.send(true);
                false
            } else {
                true
            }
        });
    }
}

pub(crate) async fn access_token(
    directory: &Path,
    id: &str,
    url: &str,
) -> Result<Option<String>, String> {
    crate::integration_transport::ensure_tls_provider();
    let file = path(directory, id)?;
    // Serialize the expiry decision as well as refresh. Two callers must not
    // both decide an old token expired before the SDK's refresh lock is taken.
    let lock_directory = directory.to_path_buf();
    let lock_id = id.to_owned();
    let _access = tokio::task::spawn_blocking(move || access_lock(&lock_directory, &lock_id))
        .await.map_err(|_| "OAuth access unavailable")??;
    let record = {
        let _gate = STORE_GATE.lock().map_err(|_| "OAuth storage unavailable")?;
        let _lock = lock_store(directory)?;
        read_record(&file)?
    };
    let Some(record) = record else {
        return Ok(None);
    };
    if record.url != url
        || record
            .credentials
            .as_ref()
            .is_none_or(|credentials| credentials.token_response.is_none())
    {
        return Ok(None);
    }
    if !current_connection(directory, id, url)? {
        return Err("This integration is no longer enabled".into());
    }
    // Already-authorized tokens do not need discovery round trips on every
    // tool call. The SDK is re-entered for expiry/refresh and issuer validation.
    if let Some(saved) = &record.credentials {
        if let Some(response) = &saved.token_response {
            let token =
                serde_json::to_value(response).map_err(|_| "Cannot inspect OAuth credentials")?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let valid = match token["expires_in"].as_u64() {
                None => true,
                Some(duration) => saved
                    .token_received_at
                    .is_some_and(|at| at.saturating_add(duration) > now.saturating_add(60)),
            };
            if valid {
                if let Some(access) = token["access_token"]
                    .as_str()
                    .filter(|token| !token.is_empty())
                {
                    return Ok(Some(access.into()));
                }
            }
        }
    }
    let store = FileStore {
        directory: directory.into(),
        id: id.into(),
        url: url.into(),
        epoch: record.epoch,
    };
    let operation = async {
        let mut manager = AuthorizationManager::new(url)
            .await
            .map_err(|_| "Cannot discover the integration's authorization settings")?;
        manager.set_credential_store(store);
        if !manager
            .initialize_from_store()
            .await
            .map_err(|_| "Reconnect this integration to continue")?
        {
            return Ok(None);
        }
        manager
            .get_access_token()
            .await
            .map(Some)
            .map_err(|_| "The integration's sign-in has expired. Reconnect it in Extensions.")
    };
    tokio::time::timeout(Duration::from_secs(40), operation)
        .await
        .map_err(|_| "Integration authorization timed out".to_string())?
        .map_err(str::to_owned)
}

struct Callback {
    manager: Arc<AgentManager>,
    store: FileStore,
    state: tokio::sync::Mutex<OAuthState>,
    redirect: String,
    host: String,
    done: watch::Sender<bool>,
}
async fn callback(
    State(callback): State<Arc<Callback>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> impl IntoResponse {
    if headers.get("host").and_then(|v| v.to_str().ok()) != Some(callback.host.as_str())
        || uri.query().is_none_or(|query| query.len() > 8192)
    {
        return (
            StatusCode::BAD_REQUEST,
            Html("Invalid authorization callback"),
        );
    }
    if !callback.store.is_current() {
        return (
            StatusCode::CONFLICT,
            Html("This sign-in was replaced or cancelled. You can close this page."),
        );
    }
    let _operation = match callback.manager.begin_local_operation() {
        Ok(operation) => operation,
        Err(_) => {
            return (
                StatusCode::CONFLICT,
                Html("The provider changed while signing in. Start sign-in again from hStudio."),
            )
        }
    };
    let url = format!("{}?{}", callback.redirect, uri.query().unwrap_or_default());
    let result = tokio::time::timeout(Duration::from_secs(40), async {
        let mut state = callback.state.lock().await;
        state.handle_callback_url(&url).await
    })
    .await;
    match result {
        Ok(Ok(())) => {
            let _ = callback
                .manager
                .integrations
                .auth_status(&callback.store.id, "notConnected", None)
                .await;
            let manager = callback.manager.clone();
            let id = callback.store.id.clone();
            tokio::spawn(async move {
                if let Ok(_operation) = manager.begin_local_operation() {
                    let (_tx, mut cancel) = watch::channel(false);
                    let _ = manager.integrations.check(&id, &mut cancel).await;
                }
            });
            let _ = callback.done.send(true);
            (
                StatusCode::OK,
                Html("Connected to hStudio. You can close this page and return to the app."),
            )
        }
        _ => {
            // An invalid/mismatched callback must not consume the sign-in flow.
            // The user can retry the authentic redirect until the flow expires.
            (
                StatusCode::BAD_REQUEST,
                Html("Sign-in could not be verified. Return to hStudio and try connecting again."),
            )
        }
    }
}

pub(crate) async fn start(
    manager: Arc<AgentManager>,
    id: String,
    client_id: Option<String>,
) -> Result<Value, String> {
    crate::integration_transport::ensure_tls_provider();
    let url = manager.integrations.oauth_endpoint(&id)?;
    let directory = manager.data_dir().join("integrations");
    let file = path(&directory, &id)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| "Cannot open the local sign-in callback")?;
    let host = listener
        .local_addr()
        .map_err(|_| "Cannot inspect the sign-in callback")?
        .to_string();
    let callback_path = format!("/oauth/{}", Uuid::new_v4());
    let redirect = format!("http://{host}{callback_path}");
    let record = Record {
        url: url.clone(),
        epoch: Uuid::new_v4().to_string(),
        credentials: None,
    };
    {
        let _gate = STORE_GATE.lock().map_err(|_| "OAuth storage unavailable")?;
        let _lock = lock_store(&directory)?;
        if !current_connection(&directory, &id, &url)? {
            return Err("This integration is no longer enabled".into());
        }
        let retained = read_record(&file)?.filter(|saved| saved.url == record.url).and_then(|saved| saved.credentials);
        write_record(&file, &Record { credentials: retained, ..record.clone() })?;
    }
    let store = FileStore {
        directory,
        id: id.clone(),
        url: url.clone(),
        epoch: record.epoch,
    };
    let mut state = OAuthState::new(&url, None)
        .await
        .map_err(|_| "Cannot initialize the integration's sign-in")?;
    if let OAuthState::Unauthorized(manager) = &mut state {
        manager.set_credential_store(store.clone());
    }
    let mut request = AuthorizationRequest::new(&redirect)
        .with_initial_scope_selection()
        .with_client_name("hStudio");
    if let Some(client_id) = client_id.filter(|id| !id.trim().is_empty()) {
        if client_id.len() > 4096 {
            return Err("Client ID is too long".into());
        }
        request = request.with_preregistered_client(client_id);
    }
    let begin =
        tokio::time::timeout(Duration::from_secs(40), state.start_authorization(request)).await;
    if !matches!(begin, Ok(Ok(()))) {
        let _=manager.integrations.auth_status(&id,"needsAuth",Some("Sign-in could not start. This server may require a client ID registered by its administrator.".into())).await;
        return Err(
            "Cannot start sign-in. Check this server's OAuth support and client ID.".into(),
        );
    }
    let authorization = state
        .get_authorization_url()
        .await
        .map_err(|_| "Cannot create the sign-in link")?;
    let (done, mut cancelled) = watch::channel(false);
    if let Ok(mut pending) = pending().lock() {
        if let Some(previous) = pending.insert(file.clone(), done.clone()) {
            let _ = previous.send(true);
        }
    }
    manager
        .integrations
        .auth_status(&id, "connecting", None)
        .await?;
    let callback = Arc::new(Callback {
        manager: manager.clone(),
        store: store.clone(),
        state: tokio::sync::Mutex::new(state),
        redirect,
        host,
        done,
    });
    let router = Router::new()
        .route(&callback_path, get(self::callback))
        .with_state(callback);
    tokio::spawn(async move {
        let server = axum::serve(listener, router).with_graceful_shutdown(async move {
            tokio::select! {_=tokio::time::sleep(AUTH_TIMEOUT)=>{},_=cancelled.changed()=>{}}
        });
        let _ = server.await;
        if store.is_current() {
            let has_token = store
                .load()
                .await
                .ok()
                .flatten()
                .is_some_and(|saved| saved.token_response.is_some());
            if !has_token {
                let _ = manager
                    .integrations
                    .auth_status(
                        &id,
                        "needsAuth",
                        Some("Sign-in was not completed. Connect again when ready.".into()),
                    )
                    .await;
            }
        }
        if let Ok(mut pending) = pending().lock() {
            if pending.get(&file).is_some_and(|sender| sender.is_closed()) {
                pending.remove(&file);
            }
        }
    });
    Ok(json!({"authorizationUrl":authorization}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Form, Json};
    use base64::Engine;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockOAuth {
        issuer: String,
        challenge: Mutex<String>,
        exchanges: AtomicUsize,
        refreshes: AtomicUsize,
    }
    struct Fixture {
        root: PathBuf,
        manager: Arc<AgentManager>,
        id: String,
        server: tokio::task::JoinHandle<()>,
        mock: Arc<MockOAuth>,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.server.abort();
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    async fn metadata(State(mock): State<Arc<MockOAuth>>) -> Json<Value> {
        Json(
            json!({"issuer":mock.issuer,"authorization_endpoint":format!("{}/authorize",mock.issuer),"token_endpoint":format!("{}/token",mock.issuer),"registration_endpoint":format!("{}/register",mock.issuer),"code_challenge_methods_supported":["S256"],"response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["none"],"authorization_response_iss_parameter_supported":true}),
        )
    }
    async fn resource(State(mock): State<Arc<MockOAuth>>) -> Json<Value> {
        Json(
            json!({"resource":format!("{}/mcp",mock.issuer),"authorization_servers":[mock.issuer],"scopes_supported":["read"]}),
        )
    }
    async fn register(Json(body): Json<Value>) -> Json<Value> {
        Json(
            json!({"client_id":"fixture-client","redirect_uris":body["redirect_uris"],"token_endpoint_auth_method":"none"}),
        )
    }
    async fn token(
        State(mock): State<Arc<MockOAuth>>,
        Form(body): Form<HashMap<String, String>>,
    ) -> impl IntoResponse {
        if body.get("grant_type").map(String::as_str) == Some("refresh_token") {
            if body.get("refresh_token").map(String::as_str) != Some("fixture-refresh") {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"invalid_grant"})),
                );
            }
            mock.refreshes.fetch_add(1, Ordering::SeqCst);
            return (
                StatusCode::OK,
                Json(
                    json!({"access_token":"refreshed-access","token_type":"Bearer","refresh_token":"fixture-refresh","expires_in":3600,"scope":"read"}),
                ),
            );
        }
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(
            body.get("code_verifier").map(String::as_str).unwrap_or(""),
        ));
        if challenge != *mock.challenge.lock().unwrap()
            || body.get("code").map(String::as_str) != Some("fixture-code")
        {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"invalid_grant"})),
            );
        }
        mock.exchanges.fetch_add(1, Ordering::SeqCst);
        (
            StatusCode::OK,
            Json(
                json!({"access_token":"initial-access","token_type":"Bearer","refresh_token":"fixture-refresh","expires_in":3600,"scope":"read"}),
            ),
        )
    }
    async fn mcp(
        State(mock): State<Arc<MockOAuth>>,
        headers: HeaderMap,
        Json(request): Json<Value>,
    ) -> axum::response::Response {
        if !headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| ["Bearer initial-access", "Bearer refreshed-access"].contains(&v))
        {
            return (
                StatusCode::UNAUTHORIZED,
                [(
                    "www-authenticate",
                    format!(
                        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
                        mock.issuer
                    ),
                )],
            )
                .into_response();
        }
        match request["method"].as_str().unwrap_or(""){
            "server/discover"=>StatusCode::NOT_FOUND.into_response(),
            "notifications/initialized"=>StatusCode::ACCEPTED.into_response(),
            "initialize"=>Json(json!({"jsonrpc":"2.0","id":request["id"],"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"oauth-fixture","version":"1"}}})).into_response(),
            _=>Json(json!({"jsonrpc":"2.0","id":request["id"],"result":{"tools":[{"name":"read","description":"Read fixture data","inputSchema":{"type":"object"}}]}})).into_response(),
        }
    }
    async fn fixture() -> Fixture {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let mock = Arc::new(MockOAuth {
            issuer: issuer.clone(),
            challenge: Mutex::new(String::new()),
            exchanges: AtomicUsize::new(0),
            refreshes: AtomicUsize::new(0),
        });
        let app=Router::new().route("/.well-known/oauth-authorization-server",get(metadata)).route("/.well-known/oauth-protected-resource",get(resource)).route("/.well-known/oauth-protected-resource/mcp",get(resource)).route("/register",axum::routing::post(register)).route("/token",axum::routing::post(token)).route("/mcp",axum::routing::post(mcp).get(|State(mock):State<Arc<MockOAuth>>|async move{(StatusCode::UNAUTHORIZED,[("www-authenticate",format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"",mock.issuer))])})).with_state(mock.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = std::env::temp_dir().join(format!("hstudio-oauth-fixture-{}", Uuid::new_v4()));
        let manager = Arc::new(AgentManager::new(&root).unwrap());
        let integration=manager.integrations.save(serde_json::from_value(json!({"id":null,"name":"OAuth fixture","transport":"http","url":format!("{issuer}/mcp"),"enabled":true,"command":"","args":[],"cwd":null,"secret":null,"env":null,"headers":null})).unwrap()).unwrap();
        Fixture {
            root,
            manager,
            id: integration.id,
            server,
            mock,
        }
    }
    async fn sign_in(fixture: &Fixture) -> (Url, String) {
        let result = start(fixture.manager.clone(), fixture.id.clone(), None)
            .await
            .unwrap();
        let url = Url::parse(result["authorizationUrl"].as_str().unwrap()).unwrap();
        let fields: HashMap<_, _> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(fields["code_challenge_method"], "S256");
        *fixture.mock.challenge.lock().unwrap() = fields["code_challenge"].clone();
        (
            Url::parse(&fields["redirect_uri"]).unwrap(),
            fields["state"].clone(),
        )
    }
    use url::Url;
    #[tokio::test]
    async fn oauth_checks_state_and_issuer_then_persists_and_refreshes_after_restart() {
        let fixture = fixture().await;
        let (mut redirect, state) = sign_in(&fixture).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        redirect
            .query_pairs_mut()
            .append_pair("code", "fixture-code")
            .append_pair("state", "wrong-state")
            .append_pair("iss", &fixture.mock.issuer);
        assert_eq!(
            client.get(redirect.clone()).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(fixture.mock.exchanges.load(Ordering::SeqCst), 0);
        redirect.set_query(None);
        redirect
            .query_pairs_mut()
            .append_pair("code", "fixture-code")
            .append_pair("state", &state)
            .append_pair("iss", "http://wrong-issuer.invalid");
        assert_eq!(
            client.get(redirect.clone()).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(fixture.mock.exchanges.load(Ordering::SeqCst), 0);
        redirect.set_query(None);
        redirect
            .query_pairs_mut()
            .append_pair("code", "fixture-code")
            .append_pair("state", &state)
            .append_pair("iss", &fixture.mock.issuer);
        assert_eq!(
            client.get(redirect).send().await.unwrap().status(),
            StatusCode::OK
        );
        assert_eq!(fixture.mock.exchanges.load(Ordering::SeqCst), 1);
        let directory = fixture.root.join("integrations");
        let file = path(&directory, &fixture.id).unwrap();
        let mut record = read_record(&file).unwrap().unwrap();
        let saved = record.credentials.as_mut().unwrap();
        assert!(saved.issuer.is_some());
        assert!(saved.token_received_at.is_some());
        saved.token_received_at = Some(1);
        write_record(&file, &record).unwrap();
        // A freshly created SDK manager uses the persisted issuance timestamp.
        let access = access_token(
            &directory,
            &fixture.id,
            &format!("{}/mcp", fixture.mock.issuer),
        )
        .await
        .unwrap();
        assert_eq!(access.as_deref(), Some("refreshed-access"));
        assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
        clear(&directory, &fixture.id).unwrap();
        assert!(access_token(
            &directory,
            &fixture.id,
            &format!("{}/mcp", fixture.mock.issuer)
        )
        .await
        .unwrap()
        .is_none());
    }
    async fn complete_sign_in(fixture: &Fixture) {
        let (mut redirect, state) = sign_in(fixture).await;
        redirect.query_pairs_mut().append_pair("code", "fixture-code").append_pair("state", &state).append_pair("iss", &fixture.mock.issuer);
        assert_eq!(reqwest::Client::builder().no_proxy().build().unwrap().get(redirect).send().await.unwrap().status(), StatusCode::OK);
    }
    #[tokio::test]
    async fn disabling_and_reenabling_preserves_real_oauth_and_invalidates_replaced_callbacks() {
        let fixture = fixture().await;
        complete_sign_in(&fixture).await;
        let directory = fixture.root.join("integrations");
        let file = path(&directory, &fixture.id).unwrap();
        let original = read_record(&file).unwrap().unwrap();
        let credentials = serde_json::to_value(&original.credentials).unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        assert_eq!(fixture.manager.integrations.check(&fixture.id, &mut cancel).await.unwrap().status, "ready");
        fixture.manager.integrations.set_enabled(&fixture.id, false).unwrap();
        assert_eq!(fixture.manager.integrations.get(&fixture.id).unwrap().status, "disabled");
        let disabled = read_record(&file).unwrap().unwrap();
        assert_ne!(disabled.epoch, original.epoch);
        assert_eq!(serde_json::to_value(&disabled.credentials).unwrap(), credentials);
        fixture.manager.integrations.set_enabled(&fixture.id, true).unwrap();
        assert_eq!(fixture.manager.integrations.get(&fixture.id).unwrap().status, "notConnected");
        assert_ne!(read_record(&file).unwrap().unwrap().epoch, disabled.epoch);
        assert_eq!(fixture.manager.integrations.check(&fixture.id, &mut cancel).await.unwrap().status, "ready");
        assert_eq!(fixture.mock.exchanges.load(Ordering::SeqCst), 1);
        // A replacement browser flow keeps the completed grant until success.
        let (mut stale_redirect, state) = sign_in(&fixture).await;
        let pending_record = read_record(&file).unwrap().unwrap();
        assert_eq!(serde_json::to_value(&pending_record.credentials).unwrap(), credentials);
        let stale = FileStore { directory: directory.clone(), id: fixture.id.clone(), url: pending_record.url.clone(), epoch: pending_record.epoch };
        fixture.manager.integrations.set_enabled(&fixture.id, false).unwrap();
        fixture.manager.integrations.set_enabled(&fixture.id, true).unwrap();
        assert!(!stale.is_current());
        assert!(stale.save(StoredCredentials::new("stale-client".into(), None, vec![], None)).await.is_err());
        stale_redirect.query_pairs_mut().append_pair("code", "fixture-code").append_pair("state", &state).append_pair("iss", &fixture.mock.issuer);
        // The cancelled loopback listener either closes or rejects the callback.
        if let Ok(response) = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap().get(stale_redirect).send().await {
            assert_eq!(response.status(), StatusCode::CONFLICT);
        }
        assert_eq!(fixture.mock.exchanges.load(Ordering::SeqCst), 1);
        assert_eq!(serde_json::to_value(&read_record(&file).unwrap().unwrap().credentials).unwrap(), credentials);
        assert_eq!(access_token(&directory, &fixture.id, &format!("{}/mcp", fixture.mock.issuer)).await.unwrap().as_deref(), Some("initial-access"));
    }
    #[tokio::test]
    async fn editor_disable_keeps_refreshed_grants_but_target_changes_revoke_them() {
        let fixture = fixture().await;
        complete_sign_in(&fixture).await;
        let directory = fixture.root.join("integrations");
        let file = path(&directory, &fixture.id).unwrap();
        let mut record = read_record(&file).unwrap().unwrap();
        record.credentials.as_mut().unwrap().token_received_at = Some(1);
        write_record(&file, &record).unwrap();
        let url = format!("{}/mcp", fixture.mock.issuer);
        assert_eq!(access_token(&directory, &fixture.id, &url).await.unwrap().as_deref(), Some("refreshed-access"));
        let credentials = serde_json::to_value(&read_record(&file).unwrap().unwrap().credentials).unwrap();
        // Explicitly resubmitting identical blank manual credentials must not
        // discard the separately stored OAuth grant.
        let edit = json!({"id":fixture.id,"name":"Edited OAuth fixture","transport":"http","url":url,"enabled":false,"secret":"","headers":{}});
        fixture.manager.integrations.save(serde_json::from_value(edit.clone()).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&read_record(&file).unwrap().unwrap().credentials).unwrap(), credentials);
        fixture.manager.integrations.set_enabled(&fixture.id, true).unwrap();
        assert_eq!(access_token(&directory, &fixture.id, &url).await.unwrap().as_deref(), Some("refreshed-access"));
        assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
        let mut moved = edit;
        moved["enabled"] = json!(true);
        moved["url"] = json!(format!("{}/other-resource", fixture.mock.issuer));
        fixture.manager.integrations.save(serde_json::from_value(moved).unwrap()).unwrap();
        assert!(!file.exists());
    }
    #[tokio::test]
    async fn replaced_or_deleted_sign_in_cannot_restore_credentials() {
        let fixture = fixture().await;
        let directory = fixture.root.join("integrations");
        let file = path(&directory, &fixture.id).unwrap();
        let (_, _) = sign_in(&fixture).await;
        let old = read_record(&file).unwrap().unwrap();
        let stale = FileStore {
            directory: directory.clone(),
            id: fixture.id.clone(),
            url: old.url.clone(),
            epoch: old.epoch,
        };
        let (_, _) = sign_in(&fixture).await;
        let fresh = read_record(&file).unwrap().unwrap();
        assert_ne!(fresh.epoch, stale.epoch);
        let credentials = StoredCredentials::new("client".into(), None, vec![], None);
        assert!(stale.save(credentials.clone()).await.is_err());
        assert_eq!(read_record(&file).unwrap().unwrap().epoch, fresh.epoch);
        let current = FileStore {
            directory: directory.clone(),
            id: fixture.id.clone(),
            url: fresh.url,
            epoch: fresh.epoch,
        };
        clear(&directory, &fixture.id).unwrap();
        assert!(current.save(credentials).await.is_err());
        assert!(!file.exists());
    }
}
