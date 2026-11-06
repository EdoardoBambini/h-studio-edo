//! Explicitly authorized MCP connections. Public summaries never contain credentials.
use crate::integration_transport::{self, Client, TransportConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{watch, Mutex as AsyncMutex};
use uuid::Uuid;

const MAX_STORE: usize = 2 * 1024 * 1024;
const MAX_TOOLS: usize = 512;

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct SavedIntegration {
    id: String,
    name: String,
    description: String,
    transport: String,
    catalog_id: Option<String>,
    icon: Option<String>,
    command: String,
    args: Vec<String>,
    cwd: Option<String>,
    url: String,
    enabled: bool,
    secret: String,
    env: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationInput {
    pub id: Option<String>,
    pub catalog_id: Option<String>,
    pub icon: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub url: String,
    pub enabled: bool,
    pub secret: Option<String>,
    pub env: Option<BTreeMap<String, String>>,
    pub headers: Option<BTreeMap<String, String>>,
}
/// Installed packages keep their reviewed recipe. This command can only patch
/// credentials already declared by that recipe, plus HTTP bearer authentication.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntegrationCredentialsInput {
    pub id: String,
    pub secret: Option<String>,
    pub env: Option<BTreeMap<String, String>>,
    pub headers: Option<BTreeMap<String, String>>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationTool {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input_schema: Value,
    pub read_only: Option<bool>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Integration {
    pub id: String,
    pub name: String,
    pub description: String,
    pub transport: String,
    pub catalog_id: Option<String>,
    pub icon: Option<String>,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub url: String,
    pub enabled: bool,
    pub has_secret: bool,
    pub env_names: Vec<String>,
    pub header_names: Vec<String>,
    pub status: String,
    pub error: Option<String>,
    pub tools: Vec<IntegrationTool>,
    pub server_name: Option<String>,
}
struct Active {
    credentials: String,
    client: Option<Client>,
    tools: Vec<IntegrationTool>,
    server_name: Option<String>,
    status: String,
    error: Option<String>,
    actual_secrets: Vec<String>,
}
impl Default for Active {
    fn default() -> Self {
        Self {
            credentials: String::new(),
            client: None,
            tools: vec![],
            server_name: None,
            status: "notConnected".into(),
            error: None,
            actual_secrets: vec![],
        }
    }
}
type Connection = Arc<AsyncMutex<Active>>;
pub struct Integrations {
    directory: PathBuf,
    store_gate: Mutex<()>,
    catalog_cache: Mutex<BTreeMap<String, Value>>,
    connections: Mutex<HashMap<String, (String, Connection)>>,
}
impl Integrations {
    pub fn new(data_dir: &Path) -> Result<Self, String> {
        let directory = data_dir.join("integrations");
        // Optional integration storage must not prevent ordinary chat startup.
        // Its own operations report retained corruption/access errors explicitly.
        let _ = crate::agent_providers::private_directory(&directory);
        let this = Self {
            directory,
            store_gate: Mutex::new(()),
            catalog_cache: Mutex::new(BTreeMap::new()),
            connections: Mutex::new(HashMap::new()),
        };
        Ok(this)
    }
    fn read(&self) -> Result<Vec<SavedIntegration>, String> {
        crate::agent_providers::private_directory(&self.directory)?;
        let path = self.directory.join("connections.json");
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(_) => return Err("Cannot inspect integrations storage".into()),
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_STORE as u64 {
            return Err("Invalid integrations storage".into());
        }
        crate::agent_providers::protect_path(&path, false)?;
        let bytes = fs::read(&path).map_err(|_| "Cannot read integrations storage")?;
        serde_json::from_slice(&bytes)
            .map_err(|_| "Integrations storage could not be read; it has been retained".into())
    }
    fn write(&self, entries: &[SavedIntegration]) -> Result<(), String> {
        let bytes = serde_json::to_vec(entries).map_err(|_| "Cannot serialize integrations")?;
        if bytes.len() > MAX_STORE {
            return Err("Integrations storage exceeds its limit".into());
        }
        let temp = self.directory.join(format!("{}.tmp", Uuid::new_v4()));
        let result = (|| {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temp)
                .map_err(|_| "Cannot write integrations")?;
            crate::agent_providers::protect_path(&temp, false)?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| "Cannot save integrations")?;
            fs::rename(&temp, self.directory.join("connections.json"))
                .map_err(|_| "Cannot replace integrations".to_string())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    fn public(&self, saved: &SavedIntegration) -> Result<Integration, String> {
        let mut public = Integration {
            catalog_id: saved.catalog_id.clone(),
            icon: saved.icon.clone(),
            id: saved.id.clone(),
            name: saved.name.clone(),
            description: saved.description.clone(),
            transport: saved.transport.clone(),
            command: saved.command.clone(),
            args: saved.args.clone(),
            cwd: saved.cwd.clone(),
            url: saved.url.clone(),
            enabled: saved.enabled,
            has_secret: !saved.secret.is_empty(),
            env_names: saved.env.keys().cloned().collect(),
            header_names: saved.headers.keys().cloned().collect(),
            status: if saved.enabled {
                "notConnected"
            } else {
                "disabled"
            }
            .into(),
            error: None,
            tools: vec![],
            server_name: None,
        };
        let connections = self
            .connections
            .lock()
            .map_err(|_| "Integration connections unavailable")?;
        if let Some((fingerprint, active)) = connections.get(&saved.id) {
            if saved.enabled && *fingerprint == saved.fingerprint()? {
                if let Ok(active) = active.try_lock() {
                    public.status = active.status.clone();
                    public.error = active.error.clone();
                    public.tools = active
                        .tools
                        .iter()
                        .map(|tool| IntegrationTool {
                            name: tool.name.clone(),
                            description: bounded_label(&tool.description, 300),
                            input_schema: Value::Null,
                            read_only: tool.read_only,
                        })
                        .collect();
                    public.server_name = active
                        .server_name
                        .as_ref()
                        .map(|name| bounded_label(name, 120));
                } else {
                    public.status = "connecting".into();
                }
            }
        }
        Ok(public)
    }
    pub fn list(&self) -> Result<Vec<Integration>, String> {
        self.read()?
            .iter()
            .map(|saved| self.public(saved))
            .collect()
    }
    pub fn get(&self, id: &str) -> Result<Integration, String> {
        self.public(&self.saved(id)?)
    }
    fn saved(&self, id: &str) -> Result<SavedIntegration, String> {
        self.read()?
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| "Integration not found".into())
    }
    pub fn revision(&self, id: &str) -> Result<String, String> {
        self.saved(id)?.fingerprint()
    }
    pub fn save(&self, input: IntegrationInput) -> Result<Integration, String> {
        let _gate = self
            .store_gate
            .lock()
            .map_err(|_| "Integrations storage unavailable")?;
        let mut entries = self.read()?;
        let previous = input
            .id
            .as_ref()
            .and_then(|id| entries.iter().find(|entry| &entry.id == id));
        if input.id.is_some() && previous.is_none() {
            return Err("Integration no longer exists".into());
        }
        let same_target = previous.is_some_and(|p| {
            p.transport == input.transport
                && if input.transport == "stdio" {
                    p.command == input.command.trim() && p.args == input.args && p.cwd == input.cwd
                } else {
                    same_http_origin(&p.url, input.url.trim())
                }
        });
        let previous_auth_should_clear = previous.is_some_and(|previous| {
            previous.url != input.url.trim()
                || previous.transport != input.transport
                || input.secret.as_ref().is_some_and(|secret| secret != &previous.secret)
                || input.headers.as_ref().is_some_and(|headers| headers != &previous.headers)
        });
        let enabled_changed = previous.is_some_and(|previous| previous.enabled != input.enabled);
        let retained = previous.filter(|_| same_target);
        let icon=match input.icon.as_deref() {Some("")=>None,Some(value)=>Some(crate::integration_icons::validate(value)?),None=>previous.and_then(|previous|previous.icon.clone()),
        };
        let mut saved = SavedIntegration {
            icon,
            catalog_id: input
                .catalog_id
                .clone()
                .or_else(|| retained.and_then(|p| p.catalog_id.clone())),
            id: previous
                .map(|p| p.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: input.name.trim().into(),
            description: input.description.trim().into(),
            transport: input.transport,
            command: input.command.trim().into(),
            args: input.args,
            cwd: input.cwd.filter(|value| !value.trim().is_empty()),
            url: input.url.trim().into(),
            enabled: input.enabled,
            secret: input
                .secret
                .unwrap_or_else(|| retained.map(|p| p.secret.clone()).unwrap_or_default()),
            env: input
                .env
                .unwrap_or_else(|| retained.map(|p| p.env.clone()).unwrap_or_default()),
            headers: input
                .headers
                .unwrap_or_else(|| retained.map(|p| p.headers.clone()).unwrap_or_default()),
        };
        if saved
            .catalog_id
            .as_ref()
            .is_some_and(|id| id.len() > 512 || id.contains(['\n', '\r', '\0']))
        {
            return Err("Invalid catalog identity".into());
        }
        saved.validate()?;
        // Never save credential values in a command line or public endpoint.
        for value in saved.secrets() {
            if value.len() >= 4
                && (saved.command.contains(value)
                    || saved.args.iter().any(|arg| arg.contains(value))
                    || saved.url.contains(value)
                    || saved.description.contains(value))
            {
                return Err(
                    "Keep credentials in the secret fields, not the command, URL or description"
                        .into(),
                );
            }
        }
        if saved.transport == "http" {
            saved.command.clear();
            saved.args.clear();
            saved.cwd = None;
            saved.env.clear();
        } else {
            saved.url.clear();
            saved.headers.clear();
            saved.secret.clear();
        }
        if let Some(index) = entries.iter().position(|entry| entry.id == saved.id) {
            entries[index] = saved.clone();
        } else {
            if entries.len() >= 32 {
                return Err(
                    "Remove a connection before adding another (32 connection limit)".into(),
                );
            }
            entries.push(saved.clone());
        }
        if enabled_changed && !previous_auth_should_clear {
            crate::integration_auth::invalidate_pending(&self.directory, &saved.id)?;
        }
        self.write(&entries)?;
        if previous_auth_should_clear {
            crate::integration_auth::clear(&self.directory, &saved.id)?;
        }
        self.connections
            .lock()
            .map_err(|_| "Integration connections unavailable")?
            .remove(&saved.id);
        self.public(&saved)
    }
    pub fn save_credentials(&self, input: IntegrationCredentialsInput,
    ) -> Result<Integration, String> {
        let _gate = self.store_gate.lock().map_err(|_| "Integrations storage unavailable")?;
        let mut entries = self.read()?;
        let index = entries.iter().position(|entry| entry.id == input.id)
            .ok_or("Integration no longer exists")?;
        let previous = &entries[index];
        let mut saved = previous.clone();
        if let Some(secret) = input.secret {
            if saved.transport != "http" {
                return Err("Supply local MCP credentials through its declared environment variables".into(),
                );
            }
            saved.secret = secret;
        }
        if let Some(env) = input.env {
            if saved.transport != "stdio" || env.keys().any(|name| !saved.env.contains_key(name)) {
                return Err("Only environment variables declared by this connection can be changed".into(),
                );
            }
            saved.env.extend(env);
        }
        if let Some(headers) = input.headers {
            if saved.transport != "http" {
                return Err("HTTP headers are unavailable for this connection".into());
            }
            let mut patched = std::collections::HashSet::new();
            for (name, value) in headers {
                let original = saved.headers.keys().find(|declared| declared.eq_ignore_ascii_case(&name))
                    .cloned().ok_or("Only headers declared by this connection can be changed")?;
                if !patched.insert(original.clone()) {
                    return Err("Each HTTP header can be changed only once".into());
                }
                saved.headers.insert(original, value);
            }
        }
        saved.validate()?;
        let _ = saved.config()?;
        for value in saved.secrets() {
            if value.len() >= 4 && (saved.command.contains(value)
                || saved.args.iter().any(|arg| arg.contains(value))
                || saved.url.contains(value) || saved.description.contains(value)) {
                return Err("Keep credentials in the secret fields, not the command, URL or description".into(),
                );
            }
        }
        if saved.fingerprint()? == previous.fingerprint()? {
            return self.public(&saved);
        }
        // Invalidate pending callbacks and token refresh before committing the
        // change, so old OAuth credentials cannot override an explicit key.
        crate::integration_auth::clear(&self.directory, &saved.id)?;
        entries[index] = saved.clone();
        self.write(&entries)?;
        self.connections.lock().map_err(|_| "Integration connections unavailable")?.remove(&saved.id);
        self.public(&saved)
    }
    /// Pause/resume a connection without reconstructing its private credentials.
    /// A new OAuth epoch prevents a callback or refresh from an earlier enabled
    /// state restoring credentials after this explicit change.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        let _gate = self.store_gate.lock().map_err(|_| "Integrations storage unavailable")?;
        let mut entries = self.read()?;
        let entry = entries.iter_mut().find(|entry| entry.id == id).ok_or("Integration no longer exists")?;
        if entry.enabled == enabled { return Ok(()); }
        if enabled { entry.validate()?; }
        crate::integration_auth::invalidate_pending(&self.directory, id)?;
        self.connections.lock().map_err(|_| "Integration connections unavailable")?.remove(id);
        entry.enabled = enabled;
        self.write(&entries)
    }
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let _gate = self
            .store_gate
            .lock()
            .map_err(|_| "Integrations storage unavailable")?;
        let mut entries = self.read()?;
        let count = entries.len();
        entries.retain(|entry| entry.id != id);
        if entries.len() == count {
            return Err("Integration no longer exists".into());
        }
        self.write(&entries)?;
        crate::integration_auth::clear(&self.directory, id)?;
        self.connections
            .lock()
            .map_err(|_| "Integration connections unavailable")?
            .remove(id);
        Ok(())
    }
    pub fn clear_connections(&self) {
        crate::integration_auth::cancel_pending(&self.directory);
        if let Ok(mut connections) = self.connections.lock() {
            connections.clear();
        }
    }
    fn connection(&self, saved: &SavedIntegration) -> Result<Connection, String> {
        if !saved.enabled {
            return Err("Enable this integration in Extensions before using it".into());
        }
        let key = saved.fingerprint()?;
        let mut map = self
            .connections
            .lock()
            .map_err(|_| "Integration connections unavailable")?;
        if let Some((fingerprint, client)) = map.get(&saved.id) {
            if fingerprint == &key {
                return Ok(client.clone());
            }
        }
        let active = Arc::new(AsyncMutex::new(Active::default()));
        map.insert(saved.id.clone(), (key, active.clone()));
        Ok(active)
    }
    fn revalidate(&self, id: &str, revision: &str) -> Result<(), String> {
        let current = self.saved(id)?;
        if !current.enabled || current.fingerprint()? != revision {
            return Err("This integration changed while the request was waiting. Try again with its current settings.".into());
        }
        Ok(())
    }
    pub async fn tools(
        &self,
        id: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Vec<IntegrationTool>, String> {
        let mut saved = self.saved(id)?;
        saved.validate()?;
        let revision = saved.fingerprint()?;
        let original_secrets = saved.secrets().map(str::to_owned).collect::<Vec<_>>();
        let connection = self.connection(&saved)?;
        let mut active = tokio::select! {guard=connection.lock()=>guard,_=cancel.changed()=>return Err("Integration request cancelled".into())};
        if *cancel.borrow() {
            return Err("Integration request cancelled".into());
        }
        self.revalidate(id, &revision)?;
        let mut config = saved.config()?;
        if saved.transport == "http" {
            match tokio::select! {
                _=cancel.changed()=>return Err("Cancelled".into()),
                token=crate::integration_auth::access_token(&self.directory,id,&saved.url)=>token,
            } {
                Ok(Some(token)) => {
                    config
                        .headers
                        .insert("authorization".into(), format!("Bearer {token}"));
                    saved.secret = token;
                }
                Ok(None) => {}
                Err(_) => {
                    active.client = None;
                    active.tools.clear();
                    active.status = "needsAuth".into();
                    active.error = Some("Sign in again to use this integration".into());
                    return Err("Sign in again to use this integration".into());
                }
            }
        }
        self.revalidate(id, &revision)?;
        let credentials = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&config.headers).map_err(|_| "Invalid integration headers")?
            )
        );
        if active.credentials != credentials {
            active.client = None;
            active.tools.clear();
            active.credentials = credentials;
        }
        if active.client.is_none() {
            active.status = "connecting".into();
            active.error = None;
            let mut actual_secrets = original_secrets.clone();
            actual_secrets.extend(saved.secrets().map(str::to_owned));
            actual_secrets.extend(config.headers.values().cloned());
            actual_secrets.sort();
            actual_secrets.dedup();
            let result=async {
                let data_dir=self.directory.parent().ok_or("Invalid integrations data directory")?;
                let mut config=config;
                tokio::select!{
                    _=cancel.changed()=>return Err("Cancelled".into()),
                    result=crate::integration_install::prepare_command(&mut config,data_dir)=>result?,
                }
                self.revalidate(id,&revision)?;
                let mut client=integration_transport::connect(&config,cancel).await?;
                let raw=client.tools(cancel).await?;
                self.revalidate(id,&revision)?;
                if raw.len()>MAX_TOOLS{return Err("This server exposes more than 512 tools; use a smaller tool set".into());}
                let mut tools=Vec::with_capacity(raw.len());
                for value in raw {
                    let value=saved.redact_value_with(value,&actual_secrets);
                    let name=value["name"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or("MCP returned an invalid tool name")?.to_string();
                    let description=value["description"].as_str().unwrap_or("").chars().take(4000).collect();
                    let schema=value.get("inputSchema").cloned().unwrap_or_else(||json!({"type":"object"}));
                    if !schema.is_object() || schema.to_string().len()>1024*1024{return Err("MCP tool schema is invalid or too large".into());}
                    tools.push(IntegrationTool{name,description,input_schema:schema,read_only:value["annotations"]["readOnlyHint"].as_bool()});
                }
                Ok::<_,String>((client,tools))
            }.await;
            match result {
                Ok((client, tools)) => {
                    active.server_name = client
                        .server_name()
                        .map(|name| saved.redact_with(name, &actual_secrets));
                    active.client = Some(client);
                    active.tools = tools;
                    active.actual_secrets = actual_secrets;
                    active.status = "ready".into();
                }
                Err(error) => {
                    let error = saved.redact_with(error, &actual_secrets);
                    active.status =
                        if error.to_lowercase().contains("auth") || error.contains("401") {
                            "needsAuth"
                        } else {
                            "error"
                        }
                        .into();
                    active.error = Some(error.clone());
                    return Err(error);
                }
            }
        }
        Ok(active.tools.clone())
    }
    /// Monitor an enabled, trusted connection without restarting a healthy
    /// process or interrupting a tool call. Network login remains user initiated.
    pub async fn probe(
        &self,
        id: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Integration, String> {
        let saved = self.saved(id)?;
        if !saved.enabled { return self.get(id); }
        let revision = saved.fingerprint()?;
        let connection = self.connection(&saved)?;
        let Ok(mut active) = connection.try_lock() else {
            // The agent currently owns this connection; leave it alone.
            return self.get(id);
        };
        self.revalidate(id, &revision)?;
        if let Some(client) = active.client.as_mut() {
            let ping = client.ping(cancel).await;
            self.revalidate(id, &revision)?;
            if ping.is_ok() {
                drop(active);
                return self.get(id);
            }
            if *cancel.borrow() { return Err("Integration check cancelled".into()); }
            // A dead connection can reconnect, including normal OAuth token
            // refresh, through the same guarded path as agent tool discovery.
            active.client = None;
            active.tools.clear();
        }
        drop(active);
        self.tools(id, cancel).await?;
        self.get(id)
    }
    pub async fn check(
        &self,
        id: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Integration, String> {
        let saved = self.saved(id)?;
        let connection = self.connection(&saved)?;
        {
            let mut active = tokio::select! {guard=connection.lock()=>guard,_=cancel.changed()=>return Err("Cancelled".into())};
            self.revalidate(id, &saved.fingerprint()?)?;
            active.client = None;
            active.tools.clear();
            active.status = "notConnected".into();
            active.error = None;
        }
        self.tools(id, cancel).await?;
        self.get(id)
    }
    #[cfg(test)]
    pub async fn call(
        &self,
        id: &str,
        name: &str,
        arguments: Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value, String> {
        let revision = self.revision(id)?;
        self.call_at_revision(id, name, arguments, &revision, cancel)
            .await
    }
    pub async fn call_at_revision(
        &self,
        id: &str,
        name: &str,
        arguments: Value,
        expected_revision: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value, String> {
        self.revalidate(id, expected_revision)?;
        if !arguments.is_object() || arguments.to_string().len() > 128 * 1024 {
            return Err("Tool arguments must be a bounded JSON object".into());
        }
        self.tools(id, cancel).await?;
        let saved = self.saved(id)?;
        let revision = saved.fingerprint()?;
        if revision != expected_revision {
            return Err("Integration configuration changed. Review the request again.".into());
        }
        let connection = self.connection(&saved)?;
        let mut active = tokio::select! {guard=connection.lock()=>guard,_=cancel.changed()=>return Err("Integration request cancelled".into())};
        if *cancel.borrow() {
            return Err("Integration request cancelled".into());
        }
        self.revalidate(id, &revision)?;
        // Validate against the exact live connection, not a schema returned
        // before another request or settings edit acquired this lock.
        let selected = active
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .ok_or("This integration does not expose that tool")?;
        crate::integration_schema::validate(&selected.input_schema, &arguments)?;
        let actual_secrets = active.actual_secrets.clone();
        let client = active
            .client
            .as_mut()
            .ok_or("Integration was disconnected; try again")?;
        let result = client
            .call(name, arguments, cancel)
            .await
            .map_err(|error| saved.redact_with(error, &actual_secrets))?;
        // Include credentials actually used by this connection, even when a
        // different caller has since refreshed the stored OAuth access token.
        let result = saved.redact_value_with(result, &actual_secrets);
        let text = serde_json::to_string(&result).map_err(|_| "Invalid integration result")?;
        if text.len() > 1024 * 1024 {
            return Err("Integration result exceeds its size limit".into());
        }
        serde_json::from_str(&text).map_err(|_| "Integration returned invalid JSON".into())
    }
    pub fn oauth_endpoint(&self, id: &str) -> Result<String, String> {
        let saved = self.saved(id)?;
        if !saved.enabled || saved.transport != "http" {
            return Err("Enable an HTTP integration before signing in".into());
        }
        validate_endpoint(&saved.url)?;
        Ok(saved.url)
    }
    pub async fn auth_status(
        &self,
        id: &str,
        status: &str,
        error: Option<String>,
    ) -> Result<(), String> {
        let saved = self.saved(id)?;
        let connection = self.connection(&saved)?;
        let mut active = connection.lock().await;
        active.client = None;
        active.tools.clear();
        active.status = status.into();
        active.error = error;
        Ok(())
    }
    pub fn installed_catalog(&self, query: &str) -> Result<Value, String> {
        let terms = query.to_lowercase();
        let mut entries = Vec::new();
        for entry in self.list()? {
            entries.push(json!({"id":entry.id,"name":entry.name,"description":entry.description,"installed":true,"enabled":entry.enabled,"status":entry.status}));
        }
        entries.retain(|entry| {
            terms.is_empty()
                || format!(
                    "{} {}",
                    entry["name"].as_str().unwrap_or(""),
                    entry["description"].as_str().unwrap_or("")
                )
                .to_lowercase()
                .contains(&terms)
        });
        entries.truncate(40);
        Ok(json!(entries.into_iter().map(|entry|json!({"id":entry["id"],"name":entry["name"],"description":entry["description"],"installed":entry["installed"].as_bool().unwrap_or(false),"enabled":entry["enabled"].as_bool().unwrap_or(false),"status":entry["status"]})).collect::<Vec<_>>()))
    }
    pub fn remember_catalog(&self, entries: &[Value]) -> Result<(), String> {
        let mut cache = self
            .catalog_cache
            .lock()
            .map_err(|_| "Integration catalog unavailable")?;
        for entry in entries.iter().take(40) {
            let Some(id) = entry["id"]
                .as_str()
                .filter(|id| {
                (id.starts_with("registry:") || id.starts_with("marketplace:")) && id.len() <= 512
            })
            else {
                continue;
            };
            if entry.to_string().len() > 32 * 1024 {
                continue;
            }
            if cache.len() >= 128 && !cache.contains_key(id) {
                if let Some(key) = cache.keys().next().cloned() {
                    cache.remove(&key);
                }
            }
            cache.insert(id.into(), entry.clone());
        }
        Ok(())
    }
    pub fn catalog_entry(&self, id: &str) -> Result<Value, String> {
        self.catalog_cache
            .lock()
            .map_err(|_| "Integration catalog unavailable")?
            .get(id)
            .cloned()
            .ok_or_else(|| {
                "This catalog entry is no longer available. Search the plugin marketplaces again.".into()
            })
    }
    pub async fn wait_for_setup(
        &self,
        id: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value, String> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(180);
        loop {
            if *cancel.borrow() {
                return Err("Cancelled".into());
            }
            if let Ok(metadata) = self.catalog_entry(id) {
                if let Some(target) = metadata.get("marketplace") {
                    let data = self.directory.parent().ok_or("Invalid plugin storage")?;
                    let source_id = target["sourceId"].as_str().ok_or("Invalid plugin source")?;
                    let entry_id = target["entryId"]
                        .as_str()
                        .ok_or("Invalid plugin identity")?;
                    let revision = target["revision"]
                        .as_str()
                        .ok_or("Invalid plugin revision")?;
                    let entry = match crate::marketplaces::installed_plugin_revision(
                        data, source_id, entry_id, revision,
                    )? {
                        Some(entry) => entry,
                        None => crate::marketplaces::reviewed_plugin(
                            data, source_id, entry_id, revision,
                        )?,
                    };
                    if entry.installed {
                        let ready: Vec<_> = self
                            .list()?
                            .into_iter()
                            .filter(|connection| {
                                entry.installed_integration_ids.contains(&connection.id)
                                    && connection.enabled
                                    && connection.status == "ready"
                            })
                            .map(|connection| connection.id)
                            .collect();
                        let disabled = crate::integration_skills::disabled_ids(data)?;
                        let skills: Vec<_> = entry
                            .installed_skill_ids
                            .into_iter()
                            .filter(|id| !disabled.contains(id))
                            .collect();
                        if !ready.is_empty() || !skills.is_empty() {
                            return Ok(
                                json!({"status":"ready","name":entry.name,"integrationIds":ready,"skillIds":skills,
                                "instructions":"Use list_integration_tools with the returned ready integrationIds, or load_skill with a returned skillId. Other connections may still need configuration."}),
                            );
                        }
                    }
                }
            }
            if let Some(ready) = self.list()?.into_iter().find(|entry| {
                (entry.id == id || entry.catalog_id.as_deref() == Some(id))
                    && entry.enabled
                    && entry.status == "ready"
            }) {
                return Ok(
                    json!({"status":"ready","integrationId":ready.id,"name":ready.name,"toolCount":ready.tools.len(),"instructions":"Discover the tools you need with list_integration_tools, then continue the user's task."}),
                );
            }
            tokio::select! {
                _=cancel.changed()=>return Err("Cancelled".into()),
                _=tokio::time::sleep_until(deadline)=>return Ok(json!({"status":"setupRequired","integrationId":id,"instructions":"Setup has not completed. Ask the user to finish connecting in Extensions on the desktop app; do not claim installation or connection succeeded."})),
                _=tokio::time::sleep(std::time::Duration::from_millis(500))=>{},
            }
        }
    }
    pub fn setup_request(&self, id: &str) -> Result<Value, String> {
        if let Ok(entry) = self.catalog_entry(id) {
            if let Some(target) = entry.get("marketplace") {
                crate::marketplaces::reviewed_plugin(
                    self.directory.parent().ok_or("Invalid plugin storage")?,
                    target["sourceId"].as_str().ok_or("Invalid plugin source")?,
                    target["entryId"]
                        .as_str()
                        .ok_or("Invalid plugin identity")?,
                    target["revision"]
                        .as_str()
                        .ok_or("Invalid plugin revision")?,
                )?;
            }
            return Ok(
                json!({"integration":entry,"setupRequired":true,"instructions":"Open Extensions in the desktop app to review installation or connection. Nothing has been installed or authorized."}),
            );
        }
        let integration = self.get(id)?;
        Ok(
            json!({"id":integration.id,"name":integration.name,"status":integration.status,"setupRequired":true,"instructions":"Review this connection in Extensions on the desktop app. No settings have been changed."}),
        )
    }
}
impl SavedIntegration {
    fn fingerprint(&self) -> Result<String, String> {
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(self).map_err(|_| "Invalid integration")?)
        ))
    }
    fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || self.name.is_empty()
            || self.name.len() > 120
            || self.description.len() > 4000
        {
            return Err(
                "Enter a name up to 120 characters and a description up to 4000 characters".into(),
            );
        }
        if !["stdio", "http"].contains(&self.transport.as_str()) {
            return Err("Choose a supported MCP transport".into());
        }
        if self.transport == "stdio" {
            if self.command.is_empty()
                || self.command.len() > 4096
                || self.command.contains(['\n', '\r', '\0'])
                || self.args.len() > 128
                || self
                    .args
                    .iter()
                    .any(|arg| arg.len() > 16384 || arg.contains('\0'))
            {
                return Err("Enter an executable and a bounded argument list".into());
            }
            if self
                .cwd
                .as_ref()
                .is_some_and(|cwd| !Path::new(cwd).is_absolute())
            {
                return Err("Working directory must be an absolute path".into());
            }
            if self.args.iter().any(|arg| {
                let a = arg.to_lowercase();
                a.starts_with("--token")
                    || a.starts_with("--api-key")
                    || a.starts_with("--password")
                    || a.starts_with("--secret")
            }) {
                return Err(
                    "Supply credentials through environment variables, not command arguments"
                        .into(),
                );
            }
        } else {
            validate_endpoint(&self.url)?;
        }
        if self.secret.len() > 16384
            || self.secret.contains(['\r', '\n', '\0'])
            || self.env.len() > 64
            || self.headers.len() > 32
        {
            return Err("Integration credentials exceed their limits".into());
        }
        for (name, value) in &self.env {
            if name.is_empty()
                || name.len() > 128
                || !name.bytes().enumerate().all(|(i, b)| {
                    b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit())
                })
                || value.len() > 16384
                || value.contains('\0')
            {
                return Err("Invalid integration environment variable".into());
            }
        }
        for (name, value) in &self.headers {
            let parsed = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| "Invalid integration header name")?;
            if [
                "host",
                "content-length",
                "connection",
                "transfer-encoding",
                "accept",
                "content-type",
                "mcp-session-id",
                "mcp-protocol-version",
            ]
            .contains(&parsed.as_str())
            {
                return Err("This HTTP header is managed by the MCP client".into());
            }
            reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| "Invalid integration header value")?;
            if value.len() > 16384 {
                return Err("Integration header value exceeds its limit".into());
            }
        }
        Ok(())
    }
    fn secrets(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.secret.as_str())
            .chain(self.env.values().map(String::as_str))
            .chain(self.headers.values().map(String::as_str))
            .filter(|s| !s.is_empty())
    }
    fn redact(&self, mut value: String) -> String {
        for secret in self.secrets() {
            value = value.replace(secret, "[redacted]");
        }
        value
    }
    fn redact_with(&self, value: String, extra: &[String]) -> String {
        let mut value = self.redact(value);
        for secret in extra.iter().filter(|secret| !secret.is_empty()) {
            value = value.replace(secret, "[redacted]");
        }
        value
    }
    fn redact_value_with(&self, value: Value, extra: &[String]) -> Value {
        match value {
            Value::String(value) => Value::String(self.redact_with(value, extra)),
            Value::Array(values) => Value::Array(
                values
                    .into_iter()
                    .map(|value| self.redact_value_with(value, extra))
                    .collect(),
            ),
            Value::Object(values) => Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| {
                        (
                            self.redact_with(key, extra),
                            self.redact_value_with(value, extra),
                        )
                    })
                    .collect(),
            ),
            value => value,
        }
    }
    fn config(&self) -> Result<TransportConfig, String> {
        // Empty fields retain the recipe's declarations for later editing but
        // must not be transmitted as authentication headers.
        let mut headers = self.headers.iter().filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (name.clone(), value.clone())).collect::<BTreeMap<_, _>>();
        if !self.secret.is_empty() {
            if headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("authorization"))
            {
                return Err("Use either the bearer token or an Authorization header".into());
            }
            headers.insert("authorization".into(), format!("Bearer {}", self.secret));
        }
        Ok(TransportConfig {
            transport: self.transport.clone(),
            command: self.command.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
            cwd: self.cwd.as_ref().map(PathBuf::from),
            url: self.url.clone(),
            headers,
        })
    }
}
pub(crate) fn validate_endpoint(value: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(value).map_err(|_| "Enter a complete MCP server URL")?;
    let local = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host == "[::1]"
            || host == "::1"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
    {
        return Err(
            "Use HTTPS, or HTTP on localhost, without URL credentials or a fragment".into(),
        );
    }
    if url.query_pairs().any(|(key, _)| {
        [
            "token",
            "api_key",
            "apikey",
            "key",
            "secret",
            "password",
            "authorization",
            "access_token",
        ]
        .contains(&key.to_lowercase().as_str())
    }) {
        return Err("Keep credentials in the secret fields, not the URL".into());
    }
    Ok(url)
}
fn bounded_label(value: &str, limit: usize) -> String {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
fn same_http_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_patches_preserve_recipes_provenance_and_omitted_secrets() {
        let (root, manager) = temp();
        let mut source = input("https://example.com/mcp");
        source.catalog_id = Some("marketplace:fixture:reviewed".into());
        source.headers = Some(BTreeMap::from([("X-API-Key".into(), "old-private-key".into(),
        )]));
        source.enabled = false;
        let entry = manager.save(source).unwrap();
        let previous = manager.saved(&entry.id).unwrap();
        let oauth = root.join("integrations/oauth");
        fs::create_dir_all(&oauth).unwrap();
        let oauth_file = oauth.join(format!("{}.json", entry.id));
        fs::write(&oauth_file, json!({"url":entry.url,"epoch":"fixture-epoch","credentials":null}).to_string(),
        ).unwrap();
        let no_change = manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, env: None, headers: None,
            }).unwrap();
        assert_eq!(no_change.id, entry.id);
        assert!(oauth_file.exists(), "An unchanged form must not sign the user out");
        let patched = manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, env: None, headers: Some(BTreeMap::from([("x-api-key".into(), "new-private-key".into(),
                )])),
            }).unwrap();
        let saved = manager.saved(&entry.id).unwrap();
        assert_eq!(saved.secret, previous.secret);
        assert_eq!(saved.headers["X-API-Key"], "new-private-key");
        assert_eq!(saved.catalog_id, previous.catalog_id);
        assert_eq!(saved.url, previous.url);
        assert_eq!(saved.name, previous.name);
        assert_eq!(saved.enabled, previous.enabled);
        assert_eq!(saved.command, previous.command);
        assert_ne!(saved.fingerprint().unwrap(), previous.fingerprint().unwrap());
        assert!(!oauth_file.exists(), "Changed credentials invalidate prior OAuth state");
        let public = serde_json::to_string(&patched).unwrap();
        assert!(!public.contains("new-private-key") && !public.contains("private-token-123"));
        let before = fs::read(root.join("integrations/connections.json")).unwrap();
        assert!(manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, env: None, headers: Some(BTreeMap::from([("X-New-Header".into(), "injected".into())]))}).is_err());
        assert_eq!(fs::read(root.join("integrations/connections.json")).unwrap(), before);
        assert!(serde_json::from_value::<IntegrationCredentialsInput>(json!({"id":entry.id,"url":"https://another.invalid/mcp"})).is_err());
        manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: Some(String::new()), env: None, headers: Some(BTreeMap::from([("X-API-Key".into(), String::new())])),
            }).unwrap();
        let cleared = manager.saved(&entry.id).unwrap();
        assert!(!manager.get(&entry.id).unwrap().has_secret);
        assert_eq!(cleared.headers["X-API-Key"], "");
        assert!(cleared.config().unwrap().headers.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn credential_environment_patches_cannot_inject_unreviewed_runtime_options() {
        let (root, manager) = temp();
        let mut source = input("");
        source.transport = "stdio".into();
        source.command = "fixture-executable".into();
        source.args = vec!["fixture-argument".into()];
        source.env = Some(BTreeMap::from([("API_KEY".into(), "previous-key".into()), ("REGION".into(), "eu".into()),
        ]));
        let entry = manager.save(source).unwrap();
        let before = fs::read(root.join("integrations/connections.json")).unwrap();
        assert!(manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, headers: None, env: Some(BTreeMap::from([("NODE_OPTIONS".into(), "--require injected.js".into())]))}).is_err());
        assert_eq!(fs::read(root.join("integrations/connections.json")).unwrap(), before);
        manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, headers: None, env: Some(BTreeMap::from([("API_KEY".into(), "next-key".into())])),
            }).unwrap();
        let saved = manager.saved(&entry.id).unwrap();
        assert_eq!(saved.env["API_KEY"], "next-key");
        assert_eq!(saved.env["REGION"], "eu");
        assert_eq!(saved.command, "fixture-executable");
        assert_eq!(saved.args, ["fixture-argument"]);
        assert!(manager.save_credentials(IntegrationCredentialsInput {id: entry.id, secret: Some("inappropriate-bearer".into()), env: None, headers: None}).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn saved_credentials_authenticate_real_mcp_requests_without_changing_the_recipe() {
        use axum::{http::{HeaderMap, StatusCode}, response::IntoResponse, routing::post, Json, Router,
        };
        let app = Router::new().route("/mcp", post(|headers: HeaderMap, Json(request): Json<Value>| async move {
            if headers.get("x-api-key").and_then(|header| header.to_str().ok()) != Some("fixture-private-key") {
                return StatusCode::FORBIDDEN.into_response();
            }
            if request["method"] == "notifications/initialized" { return StatusCode::ACCEPTED.into_response(); }
            let result = match request["method"].as_str().unwrap_or("") {
                "initialize" => json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"credential-fixture","version":"1"}}),
                "tools/list" => json!({"tools":[{"name":"check_authentication","inputSchema":{"type":"object"}}]}),
                "tools/call" => json!({"content":[{"type":"text","text":"Authenticated request completed"}]}),
                _ => json!({}),
            };
            Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result})).into_response()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (root, manager) = temp();
        let mut source = input(&endpoint);
        source.catalog_id = Some("marketplace:fixture:reviewed".into());
        source.secret = None;
        source.headers = Some(BTreeMap::from([("X-API-Key".into(), String::new())]));
        let entry = manager.save(source).unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        assert!(manager.check(&entry.id, &mut cancel).await.is_err());
        let patched = manager.save_credentials(IntegrationCredentialsInput {id: entry.id.clone(), secret: None, env: None, headers: Some(BTreeMap::from([("X-API-Key".into(), "fixture-private-key".into(),
                )])),
            }).unwrap();
        assert_eq!(patched.url, endpoint);
        assert_eq!(patched.catalog_id, entry.catalog_id);
        assert_eq!(manager.check(&entry.id, &mut cancel).await.unwrap().status, "ready");
        let result = manager.call(&entry.id, "check_authentication", json!({}), &mut cancel).await.unwrap();
        assert_eq!(result["content"][0]["text"], "Authenticated request completed");
        manager.clear_connections();
        server.abort();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn catalog_has_no_fixed_suggestions_and_preserves_saved_connections() {
        let (root, manager) = temp();
        assert_eq!(manager.installed_catalog("").unwrap(), json!([]));
        assert!(manager.catalog_entry("unconfigured-service").is_err());
        let mut config = input("https://example.com/mcp");
        config.catalog_id = Some("previous-catalog-id".into());
        let saved = manager.save(config).unwrap();
        let before = fs::read(root.join("integrations/connections.json")).unwrap();
        let catalog = manager.installed_catalog("").unwrap();
        assert_eq!(catalog.as_array().unwrap().len(), 1);
        assert_eq!(catalog[0]["id"], saved.id);
        assert_eq!(manager.setup_request(&saved.id).unwrap()["id"], saved.id);
        assert_eq!(fs::read(root.join("integrations/connections.json")).unwrap(), before);
        let reopened = Integrations::new(&root).unwrap();
        assert_eq!(reopened.get(&saved.id).unwrap().catalog_id, Some("previous-catalog-id".into()));
        fs::remove_dir_all(root).unwrap();
    }
    fn temp() -> (PathBuf, Integrations) {
        let root = std::env::temp_dir().join(format!("hstudio-integrations-{}", Uuid::new_v4()));
        let manager = Integrations::new(&root).unwrap();
        (root, manager)
    }
    fn input(url: &str) -> IntegrationInput {
        IntegrationInput {
            icon: None,            id: None,
            catalog_id: None,
            name: "Fixture".into(),
            description: "Test server".into(),
            transport: "http".into(),
            command: String::new(),
            args: vec![],
            cwd: None,
            url: url.into(),
            enabled: true,
            secret: Some("private-token-123".into()),
            env: None,
            headers: None,
        }
    }
    #[test]
    fn summaries_never_return_credentials_and_secret_reuse_is_origin_bound() {
        let (root, manager) = temp();
        let first = manager.save(input("https://example.com/mcp")).unwrap();
        let text = serde_json::to_string(&first).unwrap();
        assert!(!text.contains("private-token-123"));
        assert!(first.has_secret);
        let mut same = input("https://example.com/other");
        same.id = Some(first.id.clone());
        same.secret = None;
        let same = manager.save(same).unwrap();
        assert!(same.has_secret);
        let mut foreign = input("https://other.example/mcp");
        foreign.id = Some(first.id.clone());
        foreign.secret = None;
        let foreign = manager.save(foreign).unwrap();
        assert!(!foreign.has_secret);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn enable_switch_preserves_private_connection_fields_and_drops_cached_clients() {
        let (root, manager) = temp();
        let mut request = input("https://example.com/mcp");
        request.secret = Some("private-bearer-token".into());
        request.headers = Some(BTreeMap::from([("X-Private".into(), "private-header".into(),
        )]));
        let entry = manager.save(request).unwrap();
        let saved = manager.saved(&entry.id).unwrap();
        let _connection = manager.connection(&saved).unwrap();
        assert!(manager.connections.lock().unwrap().contains_key(&entry.id));
        manager.set_enabled(&entry.id, false).unwrap();
        assert!(!manager.connections.lock().unwrap().contains_key(&entry.id));
        manager.set_enabled(&entry.id, true).unwrap();
        assert_eq!(serde_json::to_value(manager.saved(&entry.id).unwrap()).unwrap(), serde_json::to_value(saved).unwrap());
        let public = serde_json::to_string(&manager.get(&entry.id).unwrap()).unwrap();
        assert!(!public.contains("private-bearer-token"));
        assert!(!public.contains("private-header"));
        let local = manager.save(serde_json::from_value(json!({"name":"Local fixture","transport":"stdio","command":"node","args":["fixture.mjs"],"enabled":true,"env":{"PRIVATE_KEY":"local-private-key"}})).unwrap()).unwrap();
        manager.set_enabled(&local.id, false).unwrap();
        manager.set_enabled(&local.id, true).unwrap();
        assert_eq!(manager.saved(&local.id).unwrap().env["PRIVATE_KEY"], "local-private-key");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn configuration_validates_endpoints_headers_and_explicit_secret_removal() {
        let (root, manager) = temp();
        assert!(manager.save(input("http://192.168.1.2/mcp")).is_err());
        assert!(manager
            .save(input("https://example.com/mcp?token=hidden"))
            .is_err());
        let entry = manager.save(input("http://127.0.0.1:1234/mcp")).unwrap();
        let mut edit = input(&entry.url);
        edit.id = Some(entry.id.clone());
        edit.secret = Some(String::new());
        assert!(!manager.save(edit).unwrap().has_secret);
        let mut edit = input(&entry.url);
        edit.id = Some(entry.id);
        edit.headers = Some(BTreeMap::from([("Host".into(), "other.example".into())]));
        assert!(manager.save(edit).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn stdio_target_changes_do_not_inherit_environment_secrets() {
        let (root, manager) = temp();
        let mut source = input("");
        source.transport = "stdio".into();
        source.command = "my-mcp".into();
        source.env = Some(BTreeMap::from([(
            "SERVICE_TOKEN".into(),
            "stdio-private".into(),
        )]));
        source.secret = None;
        let first = manager.save(source).unwrap();
        assert_eq!(first.env_names, vec!["SERVICE_TOKEN"]);
        assert!(!serde_json::to_string(&first)
            .unwrap()
            .contains("stdio-private"));
        let mut edit = input("");
        edit.transport = "stdio".into();
        edit.command = "another-mcp".into();
        edit.id = Some(first.id.clone());
        edit.secret = None;
        assert!(manager.save(edit).unwrap().env_names.is_empty());
        manager.delete(&first.id).unwrap();
        assert!(manager.list().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn disabled_connections_never_execute_and_catalog_stays_compact() {
        let (root, manager) = temp();
        let mut entry = input("https://example.com/mcp");
        entry.enabled = false;
        let entry = manager.save(entry).unwrap();
        let (_tx, mut rx) = watch::channel(false);
        assert!(manager
            .tools(&entry.id, &mut rx)
            .await
            .unwrap_err()
            .contains("Enable"));
        let catalog = manager.installed_catalog("Fixture").unwrap();
        let entry = &catalog[0];
        assert!(entry.get("command").is_none());
        assert!(entry.get("args").is_none());
        assert!(entry["description"].as_str().unwrap().len() < 200);
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn explicit_check_reconnects_refreshes_inventory_and_recovers_after_failure() {
        use axum::{extract::State, http::StatusCode, response::IntoResponse, routing::post, Json, Router,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        let phase=Arc::new(AtomicUsize::new(0));
        let handshakes=Arc::new(AtomicUsize::new(0));
        let pings=Arc::new(AtomicUsize::new(0));
        let app=Router::new().route("/mcp",post(|State((phase,handshakes,pings)):State<(Arc<AtomicUsize>,Arc<AtomicUsize>,Arc<AtomicUsize>)>,Json(request):Json<Value>| async move {
            let method=request["method"].as_str().unwrap_or("");
            if method=="server/discover" {return StatusCode::NOT_FOUND.into_response();}
            if method=="notifications/initialized" {return StatusCode::ACCEPTED.into_response();}
            let current=phase.load(Ordering::SeqCst);
            if method == "ping" && current == 4 {
                return Json(json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32601,"message":"Method not found"}})).into_response();
            }
            let result=match method {
                "initialize"=>{
                    handshakes.fetch_add(1,Ordering::SeqCst);
                    if current==2{return StatusCode::SERVICE_UNAVAILABLE.into_response();}
                    json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"reconnect-fixture","version":"1"}})
                },
                "ping"=>{pings.fetch_add(1,Ordering::SeqCst);json!({})},
                "tools/call"=>panic!("A health check must never execute a tool"),
                "tools/list"=>json!({"tools":[{"name":if current==0{"initial_tool"}else{"changed_tool"},"inputSchema":{"type":"object"}}]}),
                _=>json!({}),
            };
            Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result})).into_response()
        })).with_state((phase.clone(),handshakes.clone(),pings.clone()));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint=format!("http://{}/mcp",listener.local_addr().unwrap());
        let server=tokio::spawn(async move{axum::serve(listener,app).await.unwrap()});
        let(root,manager)=temp();let entry=manager.save(input(&endpoint)).unwrap();
        let(_tx,mut cancel)=watch::channel(false);
        assert_eq!(manager.tools(&entry.id,&mut cancel).await.unwrap()[0].name,"initial_tool");
        phase.store(1,Ordering::SeqCst);
        assert_eq!(manager.tools(&entry.id,&mut cancel).await.unwrap()[0].name,"initial_tool");
        assert_eq!(handshakes.load(Ordering::SeqCst),1);
        let monitored = manager.probe(&entry.id, &mut cancel).await.unwrap();
        assert_eq!(monitored.status, "ready");
        assert_eq!(monitored.tools[0].name, "initial_tool");
        assert_eq!(handshakes.load(Ordering::SeqCst), 1, "Monitoring must reuse the live connection");
        assert_eq!(pings.load(Ordering::SeqCst), 1);
        let connection = manager.connection(&manager.saved(&entry.id).unwrap()).unwrap();
        let guard = connection.lock().await;
        let monitored = tokio::time::timeout(std::time::Duration::from_millis(100), manager.probe(&entry.id, &mut cancel),
        ).await.unwrap().unwrap();
        assert_eq!(monitored.status, "connecting");
        assert_eq!(pings.load(Ordering::SeqCst), 1, "An active tool call must not be probed or reset");
        drop(guard);
        let refreshed=manager.check(&entry.id,&mut cancel).await.unwrap();
        assert_eq!(refreshed.status,"ready");assert_eq!(refreshed.tools[0].name,"changed_tool");
        assert_eq!(handshakes.load(Ordering::SeqCst),2);
        phase.store(2,Ordering::SeqCst);
        assert!(manager.check(&entry.id,&mut cancel).await.is_err());
        let failed=manager.get(&entry.id).unwrap();assert_eq!(failed.status,"error");assert!(failed.tools.is_empty());
        phase.store(3,Ordering::SeqCst);
        let recovered=manager.check(&entry.id,&mut cancel).await.unwrap();
        assert_eq!(recovered.status,"ready");assert_eq!(recovered.tools[0].name,"changed_tool");
        assert_eq!(handshakes.load(Ordering::SeqCst),4);
        phase.store(4, Ordering::SeqCst);
        assert_eq!(manager.probe(&entry.id, &mut cancel).await.unwrap().status, "ready");
        assert_eq!(handshakes.load(Ordering::SeqCst), 4, "A server without ping must not be restarted");
        manager.clear_connections();server.abort();fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupt_and_symlinked_storage_is_retained_and_rejected() {
        let (root, manager) = temp();
        let path = root.join("integrations/connections.json");
        fs::write(&path, b"broken").unwrap();
        assert!(manager.list().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        #[cfg(unix)]
        {
            fs::remove_file(&path).unwrap();
            let outside = root.join("outside");
            fs::write(&outside, b"[]").unwrap();
            std::os::unix::fs::symlink(&outside, &path).unwrap();
            assert!(manager.list().is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn error_and_tool_result_redaction_preserve_json_escaping() {
        let saved = SavedIntegration {
            secret: "secret\"value".into(),
            ..Default::default()
        };
        let value = saved.redact_value_with(json!({"content":[{"text":"secret\"value"}]}), &[]);
        assert_eq!(value["content"][0]["text"], "[redacted]");
    }
    #[tokio::test]
    async fn requests_queued_before_disable_cannot_open_stale_connections() {
        let (root, manager) = temp();
        let manager = Arc::new(manager);
        let entry = manager.save(input("http://127.0.0.1:1/mcp")).unwrap();
        let saved = manager.saved(&entry.id).unwrap();
        let connection = manager.connection(&saved).unwrap();
        let guard = connection.lock().await;
        let task_manager = manager.clone();
        let id = entry.id.clone();
        let task = tokio::spawn(async move {
            let (_tx, mut rx) = watch::channel(false);
            task_manager.tools(&id, &mut rx).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        let mut edit = input(&entry.url);
        edit.id = Some(entry.id);
        edit.enabled = false;
        manager.save(edit).unwrap();
        drop(guard);
        let error = task.await.unwrap().unwrap_err();
        assert!(error.contains("changed"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn public_metadata_omits_large_schemas_and_bounds_labels() {
        let (root, manager) = temp();
        let entry = manager.save(input("https://example.com/mcp")).unwrap();
        let saved = manager.saved(&entry.id).unwrap();
        let connection = manager.connection(&saved).unwrap();
        {
            let mut active = connection.lock().await;
            active.status = "ready".into();
            active.server_name = Some("測".repeat(100));
            active.tools = vec![IntegrationTool {
                name: "fixture_tool".into(),
                description: "é".repeat(500),
                input_schema: json!({"type":"object","description":"large".repeat(40000)}),
                read_only: Some(true),
            }];
        }
        let public = manager.get(&entry.id).unwrap();
        let value = serde_json::to_value(&public).unwrap();
        assert!(value["tools"][0].get("inputSchema").is_none());
        assert_eq!(public.tools[0].name, "fixture_tool");
        assert!(public.tools[0].description.len() <= 300);
        assert!(public.server_name.unwrap().len() <= 120);
        let active = connection.lock().await;
        assert!(active.tools[0].input_schema.to_string().len() > 128 * 1024);
        drop(active);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn actual_connection_credentials_are_redacted_after_token_rotation() {
        let saved = SavedIntegration {
            secret: "new-oauth-token".into(),
            ..Default::default()
        };
        let value = saved.redact_value_with(
            json!({"old-oauth-token":{"text":"new-oauth-token and old-oauth-token"}}),
            &["old-oauth-token".into()],
        );
        assert_eq!(value["[redacted]"]["text"], "[redacted] and [redacted]");
    }
}
