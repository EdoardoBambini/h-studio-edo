//! User-configured OpenAI-compatible chat connections. Secrets never enter a
//! session, model response, diagnostics, or the public connection summaries.
use crate::agent::AgentTarget;
use crate::model_api::ModelDetails;
#[path = "model_discovery.rs"]
mod discovery;
#[cfg(test)]
#[path = "model_metadata_tests.rs"]
mod metadata_tests;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

const MAX_STORE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedModel {
    id: String,
    provider_id: String,
    provider_name: String,
    base_url: String,
    model_id: String,
    display_name: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    context_tokens: Option<u32>,
    #[serde(default)]
    reasoning_effort_levels: Vec<String>,
    #[serde(default)]
    metadata: Option<ModelDetails>,
    #[serde(default)]
    context_source: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalModel {
    pub id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub base_url: String,
    pub model_id: String,
    pub display_name: String,
    pub context_tokens: Option<u32>,
    pub reasoning_effort_levels: Vec<String>,
    pub has_api_key: bool,
    pub header_names: Vec<String>,
    pub metadata: Option<ModelDetails>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalModelInput {
    pub id: Option<String>,
    pub provider_id: String,
    pub provider_name: String,
    pub base_url: String,
    pub model_id: String,
    pub display_name: String,
    /// Omission preserves an existing secret; an empty string removes it.
    pub api_key: Option<String>,
    /// Omission preserves existing headers; an empty object removes them.
    pub headers: Option<BTreeMap<String, String>>,
    pub context_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_effort_levels: Vec<String>,
}
impl SavedModel {
    fn public(&self) -> ExternalModel {
        ExternalModel {
            id: self.id.clone(),
            provider_id: self.provider_id.clone(),
            provider_name: self.provider_name.clone(),
            base_url: self.base_url.clone(),
            model_id: self.model_id.clone(),
            display_name: self.display_name.clone(),
            context_tokens: self.context_tokens,
            reasoning_effort_levels: self.reasoning_effort_levels.clone(),
            has_api_key: !self.api_key.is_empty(),
            header_names: self.headers.keys().cloned().collect(),
            metadata: self.metadata.clone(),
        }
    }
    fn request_headers(&self) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::new();
        for (name, value) in &self.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| "Invalid provider header name")?;
            if [
                "host",
                "content-length",
                "transfer-encoding",
                "connection",
                "upgrade",
                "content-type",
                "accept",
                "accept-encoding",
            ]
            .contains(&name.as_str())
            {
                return Err("Provider headers may contain authentication or provider options, not transport headers".into());
            }
            let mut value =
                HeaderValue::from_str(value).map_err(|_| "Invalid provider header value")?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        if !self.api_key.is_empty() {
            if headers.contains_key(AUTHORIZATION) {
                return Err("Use an API key or a custom Authorization header, not both".into());
            }
            let mut value = HeaderValue::from_str(&format!("Bearer {}", self.api_key))
                .map_err(|_| "Invalid API key")?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        Ok(headers)
    }
}

pub struct ExternalModelStore {
    directory: PathBuf,
    models: Mutex<Vec<SavedModel>>,
    metadata_refreshes: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<Option<MetadataRefresh>>>>>,
}
#[derive(PartialEq)]
struct MetadataIdentity {
    base_url: String,
    model_id: String,
    api_key: String,
    headers: BTreeMap<String, String>,
}
struct MetadataRefresh { identity: MetadataIdentity, completed: Instant }
const METADATA_REFRESH_TTL: Duration = Duration::from_secs(30);
impl MetadataIdentity {
    fn of(model: &SavedModel) -> Self {
        Self {base_url:model.base_url.clone(),model_id:model.model_id.clone(),api_key:model.api_key.clone(),headers:model.headers.clone()}
    }
}
fn retain_known_metadata(fresh: ModelDetails, previous: Option<&ModelDetails>) -> ModelDetails {
    // Only the explicit identity-only fallback is inconclusive. An authoritative
    // response, including unknown/null capabilities, replaces old metadata.
    if discovery::is_generic_identity(&fresh) {
        if let Some(old) = previous {
            let mut retained = old.clone();
            retained.provider = fresh.provider;
            return retained;
        }
    }
    fresh
}
impl ExternalModelStore {
    pub fn new(data: &Path) -> Result<Self, String> {
        let directory = data.join("agent/connections");
        private_directory(&directory)?;
        let path = directory.join("models.json");
        let models = if path.exists() {
            if fs::symlink_metadata(&path)
                .map_err(|_| "Cannot inspect provider storage")?
                .file_type()
                .is_symlink()
            {
                return Err("Provider storage must not be a symbolic link".into());
            }
            protect_path(&path, false)?;
            let metadata = fs::metadata(&path).map_err(|_| "Cannot inspect provider storage")?;
            if metadata.len() > MAX_STORE_BYTES {
                return Err("Provider storage exceeds its size limit".into());
            }
            let models: Vec<SavedModel> = serde_json::from_slice(
                &fs::read(&path).map_err(|_| "Cannot read provider storage")?,
            )
            .map_err(|_| "Cannot read saved provider connections")?;
            if models.len() > 128 {
                return Err("Too many saved provider models".into());
            }
            for model in &models {
                Uuid::parse_str(&model.id).map_err(|_| "Invalid saved provider identity")?;
                normalize_base_url(&model.base_url)?;
                model.request_headers()?;
            }
            models
        } else {
            vec![]
        };
        Ok(Self {
            directory,
            models: Mutex::new(models),
            metadata_refreshes: Mutex::new(BTreeMap::new()),
        })
    }
    pub(crate) fn reload(&self) -> Result<(), String> {
        let root = self
            .directory
            .parent()
            .and_then(Path::parent)
            .ok_or("Invalid provider storage directory")?;
        let latest = Self::new(root)?;
        *self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")? = latest
            .models
            .into_inner()
            .map_err(|_| "Provider storage unavailable")?;
        let ids = self.models.lock().map_err(|_| "Provider storage unavailable")?
            .iter().map(|model| model.id.clone()).collect::<Vec<_>>();
        self.metadata_refreshes.lock().map_err(|_| "Provider metadata unavailable")?
            .retain(|id,_| ids.contains(id));
        Ok(())
    }
    pub fn list(&self) -> Result<Vec<ExternalModel>, String> {
        let models = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?;
        Ok(models.iter().map(SavedModel::public).collect())
    }
    pub fn get(&self, id: &str) -> Result<ExternalModel, String> {
        self.models
            .lock()
            .map_err(|_| "Provider storage unavailable")?
            .iter()
            .find(|m| m.id == id)
            .map(SavedModel::public)
            .ok_or_else(|| {
                "External model not found. Add its connection again or select another model.".into()
            })
    }
    pub fn save(&self, input: ExternalModelInput) -> Result<ExternalModel, String> {
        let mut models = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?;
        let previous = match input.id.as_deref() {
            Some(id) => Some(
                models
                    .iter()
                    .find(|m| m.id == id)
                    .ok_or("External model not found")?,
            ),
            None => None,
        };
        let text = |value: String, label: &str, maximum: usize| -> Result<String, String> {
            let value = value.trim();
            if value.is_empty() || value.len() > maximum || value.chars().any(char::is_control) {
                return Err(format!("Enter a valid {label}"));
            }
            Ok(value.to_owned())
        };
        let provider_id = text(input.provider_id, "provider ID", 128)?;
        if !provider_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(
                "Provider ID may contain letters, numbers, hyphens, periods and underscores".into(),
            );
        }
        let base_url = normalize_base_url(&input.base_url)?;
        let changed_identity =
            previous.is_some_and(|p| p.base_url != base_url || p.model_id != input.model_id.trim());
        // Credentials belong to an origin, not to this UI row. Editing a
        // hostname, protocol or port must never forward a previous provider's
        // secrets to the new endpoint during automatic metadata discovery.
        let changed_origin =
            previous.is_some_and(|p| match (Url::parse(&p.base_url), Url::parse(&base_url)) {
                (Ok(old), Ok(new)) => old.origin() != new.origin(),
                _ => true,
            });
        let same_context = previous.is_some_and(|p| p.context_tokens == input.context_tokens);
        let was_automatic =
            previous.is_some_and(|p| p.context_source.as_deref() == Some("provider"));
        let context_tokens = if changed_identity && same_context && was_automatic {
            None
        } else {
            input.context_tokens
        };
        let model = SavedModel {
            id: previous.map_or_else(|| Uuid::new_v4().to_string(), |p| p.id.clone()),
            provider_id,
            provider_name: text(input.provider_name, "provider name", 160)?,
            base_url,
            model_id: text(input.model_id, "model ID", 512)?,
            display_name: text(input.display_name, "model display name", 160)?,
            api_key: input.api_key.unwrap_or_else(|| {
                previous
                    .filter(|_| !changed_origin)
                    .map(|p| p.api_key.clone())
                    .unwrap_or_default()
            }),
            headers: input.headers.unwrap_or_else(|| {
                previous
                    .filter(|_| !changed_origin)
                    .map(|p| p.headers.clone())
                    .unwrap_or_default()
            }),
            context_tokens,
            context_source: context_tokens.map(|_| {
                if same_context && was_automatic {
                    "provider"
                } else {
                    "manual"
                }
                .into()
            }),
            reasoning_effort_levels: if changed_identity {
                vec![]
            } else {
                input.reasoning_effort_levels
            },
            metadata: previous
                .filter(|_| !changed_identity)
                .and_then(|p| p.metadata.clone()),
        };
        if model.api_key.len() > 16 * 1024
            || model.headers.len() > 32
            || model
                .headers
                .iter()
                .any(|(k, v)| k.len() > 128 || v.len() > 16 * 1024)
        {
            return Err("Provider credentials exceed their size limit".into());
        }
        if model
            .context_tokens
            .is_some_and(|c| !(1024..=16_777_216).contains(&c))
        {
            return Err("Context limit must be at least 1024 tokens, or left unknown".into());
        }
        if model.reasoning_effort_levels.len() > 16
            || model.reasoning_effort_levels.iter().any(|v| {
                v.is_empty()
                    || v.len() > 64
                    || !v
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            })
        {
            return Err("Invalid reasoning effort levels".into());
        }
        model.request_headers()?;
        let mut next = models.clone();
        if let Some(index) = next.iter().position(|m| m.id == model.id) {
            next[index] = model.clone();
        } else {
            if next.len() >= 128 {
                return Err(
                    "Remove an external model before adding another (128 model limit)".into(),
                );
            }
            next.push(model.clone());
        }
        self.persist(&next)?;
        *models = next;
        Ok(model.public())
    }
    pub async fn refresh_metadata(&self, id: &str) -> Result<ExternalModel, String> {
        self.refresh_metadata_with_policy(id, true).await
    }
    /// Automatic reads are limited to the selected model and share one in-flight
    /// request with UI/send. Failed attempts also back off, retaining prior data.
    pub async fn refresh_metadata_if_stale(&self, id: &str) -> Result<ExternalModel, String> {
        self.refresh_metadata_with_policy(id, false).await
    }
    async fn refresh_metadata_with_policy(&self, id: &str, force: bool) -> Result<ExternalModel, String> {
        self.get(id)?;
        let started = Instant::now();
        let gate = self.metadata_refreshes.lock().map_err(|_| "Provider metadata unavailable")?
            .entry(id.to_owned()).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(None))).clone();
        let mut checked = gate.lock().await;
        let snapshot = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?
            .iter()
            .find(|model| model.id == id)
            .cloned()
            .ok_or("External model not found")?;
        let identity = MetadataIdentity::of(&snapshot);
        if checked.as_ref().is_some_and(|last| last.identity == identity
            && (last.completed >= started || !force && last.completed.elapsed() < METADATA_REFRESH_TTL)) {
            return self.get(id);
        }
        let result = self.refresh_metadata_from(&snapshot).await;
        *checked = Some(MetadataRefresh {identity,completed:Instant::now()});
        result
    }
    async fn refresh_metadata_from(&self, snapshot: &SavedModel) -> Result<ExternalModel, String> {
        let id = snapshot.id.as_str();
        let Some(details) = discovery::discover(&snapshot).await else {
            return self.get(id);
        };
        let mut models = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?;
        let mut next = models.clone();
        let current = next
            .iter_mut()
            .find(|model| model.id == id)
            .ok_or("External model was removed")?;
        if current.base_url != snapshot.base_url
            || current.model_id != snapshot.model_id
            || current.api_key != snapshot.api_key
            || current.headers != snapshot.headers
        {
            return Ok(current.public());
        }
        let details = retain_known_metadata(details,current.metadata.as_ref());
        if current.context_tokens.is_none() || current.context_source.as_deref() == Some("provider")
        {
            current.context_tokens = details.context_tokens;
            current.context_source = current.context_tokens.map(|_| "provider".into());
        }
        current.reasoning_effort_levels = details
            .capabilities
            .reasoning_effort_levels
            .clone()
            .unwrap_or_default();
        current.metadata = Some(details);
        let public = current.public();
        self.persist(&next)?;
        *models = next;
        Ok(public)
    }
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut models = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?;
        let next = models
            .iter()
            .filter(|m| m.id != id)
            .cloned()
            .collect::<Vec<_>>();
        self.persist(&next)?;
        *models = next;
        self.metadata_refreshes.lock().map_err(|_| "Provider metadata unavailable")?.remove(id);
        Ok(())
    }
    pub fn target(&self, id: &str) -> Result<AgentTarget, String> {
        let models = self
            .models
            .lock()
            .map_err(|_| "Provider storage unavailable")?;
        let model = models
            .iter()
            .find(|m| m.id == id)
            .ok_or("External model connection was removed")?;
        let endpoint = normalize_base_url(&model.base_url)?;
        Ok(AgentTarget {
            provider: model.metadata.as_ref().and_then(|metadata| metadata.provider.clone()),
            chat_url: format!("{endpoint}/chat/completions"),
            endpoint,
            profile_alias: model.model_id.clone(),
            profile_id: None,
            context_tokens: model.context_tokens.unwrap_or(0),
            context_limit_override: model.context_tokens.filter(|_| model.context_source.as_deref() != Some("provider")),
            image_input: model.metadata.as_ref().and_then(|details| details.capabilities.image_input) == Some(true),
            tool_calls: model.metadata.as_ref().and_then(|details| details.capabilities.tool_calls),
            external_model_id: Some(model.id.clone()),
            headers: model.request_headers()?,
        })
    }
    fn persist(&self, models: &[SavedModel]) -> Result<(), String> {
        let bytes =
            serde_json::to_vec(models).map_err(|_| "Cannot serialize provider connections")?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err("Provider storage exceeds its size limit".into());
        }
        let temporary = self.directory.join(format!("{}.tmp", Uuid::new_v4()));
        let result = (|| -> Result<(), String> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temporary)
                .map_err(|_| "Cannot write provider connections")?;
            protect_path(&temporary, false)?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| "Cannot save provider connections")?;
            fs::rename(&temporary, self.directory.join("models.json"))
                .map_err(|_| "Cannot replace provider connections".into())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

/// HTTP is confined to literal private/loopback addresses or localhost. Avoid
/// DNS rebinding and accidental public plaintext credentials; DNS names use TLS.
pub fn normalize_base_url(value: &str) -> Result<String, String> {
    let mut url = Url::parse(value.trim()).map_err(|_| "Enter a complete provider base URL")?;
    if !["https", "http"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Use an HTTP(S) base URL without embedded credentials, query parameters or fragments"
                .into(),
        );
    }
    if url.scheme() == "http" {
        let private = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => {
                ip.is_loopback()
                    || (ip.segments()[0] & 0xfe00 == 0xfc00)
                    || ip
                        .to_ipv4_mapped()
                        .is_some_and(|ip| ip.is_private() || ip.is_loopback())
            }
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            _ => false,
        };
        if !private {
            return Err("Use HTTPS for remote providers. Local HTTP requires localhost or a private LAN IP address.".into());
        }
    }
    if url.port() == Some(0) {
        return Err("Provider port must be greater than zero".into());
    }
    let path = url.path().trim_end_matches('/').to_owned();
    if path.ends_with("/chat/completions") {
        return Err("Enter the API base URL, such as https://provider.example/v1, without /chat/completions".into());
    }
    url.set_path(if path.is_empty() { "/v1" } else { &path });
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

pub(crate) fn private_directory(path: &Path) -> Result<(), String> {
    if path.exists()
        && fs::symlink_metadata(path)
            .map_err(|_| "Cannot inspect provider directory")?
            .file_type()
            .is_symlink()
    {
        return Err("Provider directory must not be a symbolic link".into());
    }
    fs::create_dir_all(path).map_err(|_| "Cannot create private provider storage")?;
    protect_path(path, true)
}
pub(crate) fn protect_path(path: &Path, directory: bool) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )
        .map_err(|_| "Cannot protect provider credentials")?;
    }
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{
                Authorization::{
                    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
                },
                SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            },
        };
        // An elevated first run can make Administrators the file's owner.
        // Bind access to the actual user SID, so the same account retains it
        // with a normal token in the before-login provider.
        let user = crate::service::current_windows_user_sid()?;
        let sddl = if directory {
            format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)")
        } else {
            format!("D:P(A;;FA;;;{user})(A;;FA;;;SY)")
        };
        let sddl = sddl.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let mut descriptor = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err("Cannot create private provider permissions".into());
        }
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let result = unsafe {
            SetFileSecurityW(
                wide.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            )
        };
        unsafe {
            LocalFree(descriptor);
        }
        if result == 0 {
            return Err("Cannot protect provider credentials".into());
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, directory);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("h-studio-providers-{}", Uuid::new_v4())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn input(base: &str) -> ExternalModelInput {
        serde_json::from_value(json!({"providerId":"local-other","providerName":"Other provider","baseUrl":base,"modelId":"example/model","displayName":"Example","apiKey":"private-test-key","headers":{"x-api-version":"version-test-secret"}})).unwrap()
    }
    #[cfg(windows)]
    #[test]
    fn windows_private_storage_grants_the_actual_user_instead_of_the_owner_group() {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{
                Authorization::{ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT},
                EqualSid, GetAce, ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION,
                GetSecurityDescriptorControl, SE_DACL_PROTECTED,
            },
            Storage::FileSystem::FILE_ALL_ACCESS,
        };
        let temp = Temp::new();
        private_directory(&temp.0).unwrap();
        let file = temp.0.join("private.json");
        fs::write(&file, b"[]").unwrap();
        protect_path(&file, false).unwrap();
        let user = crate::service::current_windows_user_sid().unwrap();
        let mut expected = Vec::new();
        for value in [user.as_str(), "S-1-5-18"] {
            let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
            let mut sid = ptr::null_mut();
            assert_ne!(unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) }, 0);
            expected.push(sid);
        }
        for path in [&temp.0, &file] {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let mut descriptor = ptr::null_mut();
            let mut acl: *mut ACL = ptr::null_mut();
            assert_eq!(unsafe {
                GetNamedSecurityInfoW(wide.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION,
                    ptr::null_mut(), ptr::null_mut(), &mut acl, ptr::null_mut(), &mut descriptor)
            }, 0);
            assert!(!acl.is_null(), "Private storage must not have a null DACL");
            let mut control = 0;
            let mut revision = 0;
            assert_ne!(unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) }, 0);
            assert_ne!(control & SE_DACL_PROTECTED, 0, "Private storage must not inherit access");
            let mut seen = [false; 2];
            assert_eq!(unsafe { (*acl).AceCount }, 2);
            for index in 0..unsafe { (*acl).AceCount } {
                let mut raw = ptr::null_mut();
                assert_ne!(unsafe { GetAce(acl, u32::from(index), &mut raw) }, 0);
                let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
                assert_eq!(ace.Header.AceType, 0, "Expected an ACCESS_ALLOWED_ACE");
                assert_eq!(ace.Mask, FILE_ALL_ACCESS);
                // Compare binary identities: SDDL abbreviates the built-in
                // Administrator SID as LA on hosted Windows runners.
                let sid = ptr::addr_of!(ace.SidStart).cast_mut().cast();
                let principal = expected.iter().position(|expected| unsafe { EqualSid(sid, *expected) } != 0)
                    .expect("Only the actual user and SYSTEM may access private storage");
                assert!(!seen[principal], "Duplicate private-storage principal");
                seen[principal] = true;
            }
            assert!(seen.into_iter().all(|present| present));
            unsafe { LocalFree(descriptor); }
        }
        for sid in expected { unsafe { LocalFree(sid); } }
    }

    #[test]
    fn configured_provider_urls_preserve_api_prefixes_and_require_tls_off_lan() {
        assert_eq!(
            normalize_base_url("https://api.example.test").unwrap(),
            "https://api.example.test/v1"
        );
        assert_eq!(
            normalize_base_url("https://api.example.test/api/v2/").unwrap(),
            "https://api.example.test/api/v2"
        );
        for allowed in [
            "http://localhost:1234/v1",
            "http://127.0.0.1:1234",
            "http://192.168.1.42:8083/v1",
            "http://[::1]:1234/v1",
            "http://[fd00::1]:1234/v1",
        ] {
            assert!(normalize_base_url(allowed).is_ok(), "{allowed}");
        }
        for denied in [
            "http://8.8.8.8/v1",
            "http://public.example/v1",
            "http://host.local/v1",
            "http://[::ffff:8.8.8.8]/v1",
            "file:///tmp/model",
            "https://name:secret@api.example/v1",
            "https://api.example/v1?key=private",
            "https://api.example/v1#private",
            "https://api.example/v1/chat/completions",
            "https://api.example:0/v1",
        ] {
            assert!(normalize_base_url(denied).is_err(), "{denied}");
        }
    }
    #[test]
    fn provider_secrets_are_native_only_persisted_privately_and_removed_with_connection() {
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        let added = store.save(input("http://127.0.0.1:9000/v1")).unwrap();
        assert!(added.has_api_key);
        let public = serde_json::to_string(&store.list().unwrap()).unwrap();
        assert!(!public.contains("private-test-key"));
        assert!(!public.contains("version-test-secret"));
        assert!(public.contains("x-api-version"));
        let restored = ExternalModelStore::new(&temp.0).unwrap();
        let target = restored.target(&added.id).unwrap();
        assert_eq!(target.chat_url, "http://127.0.0.1:9000/v1/chat/completions");
        assert_eq!(target.profile_alias, "example/model");
        assert_eq!(target.context_tokens, 0); // Do not invent provider metadata.
        assert_eq!(target.headers[AUTHORIZATION], "Bearer private-test-key");
        let redacted =
            target.redact_error("Bearer private-test-key, private-test-key, version-test-secret");
        assert!(
            !redacted.contains("private-test-key") && !redacted.contains("version-test-secret")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&store.directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(store.directory.join("models.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let mut edit = input("http://127.0.0.1:9000/v1");
        edit.id = Some(added.id.clone());
        edit.api_key = None;
        edit.headers = None;
        store.save(edit).unwrap();
        assert_eq!(
            store.target(&added.id).unwrap().headers[AUTHORIZATION],
            "Bearer private-test-key"
        );
        let mut clear = input("http://127.0.0.1:9000/v1");
        clear.id = Some(added.id.clone());
        clear.api_key = Some(String::new());
        clear.headers = Some(BTreeMap::new());
        store.save(clear).unwrap();
        assert!(store.target(&added.id).unwrap().headers.is_empty());
        store.delete(&added.id).unwrap();
        assert!(ExternalModelStore::new(&temp.0)
            .unwrap()
            .list()
            .unwrap()
            .is_empty());
        assert!(!fs::read_to_string(store.directory.join("models.json"))
            .unwrap()
            .contains("private-test-key"));
    }
    #[test]
    fn editing_an_origin_never_inherits_another_endpoints_secrets() {
        for changed in [
            "https://other.example.test/v1",
            "https://api.example.test:8443/v1",
            "http://127.0.0.1:9000/v1",
        ] {
            let temp = Temp::new();
            let store = ExternalModelStore::new(&temp.0).unwrap();
            let saved = store.save(input("https://api.example.test/v1")).unwrap();
            let mut edit = input(changed);
            edit.id = Some(saved.id.clone());
            edit.api_key = None;
            edit.headers = None;
            let updated = store.save(edit).unwrap();
            assert!(!updated.has_api_key, "{changed}");
            assert!(updated.header_names.is_empty(), "{changed}");
            assert!(store.target(&saved.id).unwrap().headers.is_empty());
            let persisted = ExternalModelStore::new(&temp.0).unwrap();
            assert!(persisted.target(&saved.id).unwrap().headers.is_empty());
        }
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        let saved = store.save(input("https://api.example.test/v1")).unwrap();
        let mut same = input("https://api.example.test:443/other/api");
        same.id = Some(saved.id.clone());
        same.api_key = None;
        same.headers = None;
        same.model_id = "another-model".into();
        store.save(same).unwrap();
        assert_eq!(
            store.target(&saved.id).unwrap().headers[AUTHORIZATION],
            "Bearer private-test-key"
        );
        let mut explicit = input("https://new.example.test/v1");
        explicit.id = Some(saved.id.clone());
        explicit.api_key = Some("replacement-key".into());
        explicit.headers = Some(BTreeMap::from([("x-new-key".into(), "new-secret".into())]));
        store.save(explicit).unwrap();
        let headers = store.target(&saved.id).unwrap().headers;
        assert_eq!(headers[AUTHORIZATION], "Bearer replacement-key");
        assert_eq!(headers["x-new-key"], "new-secret");
        assert!(!headers.contains_key("x-api-version"));
    }
    #[tokio::test]
    async fn changed_origin_metadata_requests_send_no_inherited_authentication() {
        use axum::{routing::get, Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let app = Router::new().route(
            "/v1/models",
            get(move |headers: HeaderMap| {
                let tx = tx.clone();
                async move {
                    tx.send(headers).await.unwrap();
                    Json(json!({"data":[{"id":"example/model"}]}))
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        let saved = store.save(input("https://api.example.test/v1")).unwrap();
        let mut edit = input(&format!("http://{address}/v1"));
        edit.id = Some(saved.id.clone());
        edit.api_key = None;
        edit.headers = None;
        store.save(edit).unwrap();
        store.refresh_metadata(&saved.id).await.unwrap();
        let headers = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!headers.contains_key(AUTHORIZATION));
        assert!(!headers.contains_key("x-api-version"));
        server.abort();
    }
    #[test]
    fn credential_validation_rejects_transport_overrides_and_header_injection() {
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        for (name, value) in [
            ("Host", "attacker"),
            ("content-length", "7"),
            ("x-key", "a\r\nb"),
            ("Authorization", "Bearer other-key"),
        ] {
            let mut value_input = input("https://api.example.test/v1");
            value_input.headers = Some(BTreeMap::from([(name.into(), value.into())]));
            assert!(store.save(value_input).is_err());
        }
        assert!(store.list().unwrap().is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn provider_store_rejects_credential_file_symlinks() {
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        let outside = temp.0.join("outside.json");
        fs::write(&outside, "[]").unwrap();
        std::os::unix::fs::symlink(&outside, store.directory.join("models.json")).unwrap();
        assert!(ExternalModelStore::new(&temp.0).is_err());
    }
    #[tokio::test]
    async fn configured_target_sends_authentication_to_selected_api_prefix_only() {
        use axum::{routing::post, Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (seen_tx, mut seen_rx) = tokio::sync::mpsc::channel(1);
        let app = Router::new().route(
            "/custom/api/chat/completions",
            post(
                move |headers: HeaderMap, Json(body): Json<serde_json::Value>| {
                    let seen_tx = seen_tx.clone();
                    async move {
                        seen_tx.send((headers, body)).await.unwrap();
                        Json(
                            json!({"choices":[{"message":{"role":"assistant","content":"ready"}}]}),
                        )
                    }
                },
            ),
        );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let temp = Temp::new();
        let store = ExternalModelStore::new(&temp.0).unwrap();
        let saved = store
            .save(input(&format!("http://{address}/custom/api")))
            .unwrap();
        let target = store.target(&saved.id).unwrap();
        let response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
            .post(&target.chat_url)
            .headers(target.headers.clone())
            .json(&json!({"model": target.profile_alias,"messages":[]}))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let (headers, body) = seen_rx.recv().await.unwrap();
        assert_eq!(headers[AUTHORIZATION], "Bearer private-test-key");
        assert_eq!(headers["x-api-version"], "version-test-secret");
        assert_eq!(body["model"], "example/model");
        server.abort();
    }
    #[test]
    fn provider_native_ca_import_keeps_certificate_and_hostname_verification() {
        // Native root loading supports this process-local override on all OSs.
        // Use a child so no test thread or installed OS trust store is changed.
        let temp = Temp::new();
        fs::create_dir_all(&temp.0).unwrap();
        let (ca, certificate, key) = private_tls_identity();
        fs::write(temp.0.join("ca.pem"), ca).unwrap();
        fs::write(temp.0.join("server.pem"), certificate).unwrap();
        fs::write(temp.0.join("server-key.pem"), key).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "agent_providers::tests::provider_native_ca_child_fixture",
                "--nocapture",
            ])
            .env("H_STUDIO_NATIVE_TLS_FIXTURE", &temp.0)
            .env("SSL_CERT_FILE", temp.0.join("ca.pem"))
            .env_remove("SSL_CERT_DIR")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "Native root TLS fixture failed:\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fn private_tls_identity() -> (String, String, String) {
        use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let ca_key = KeyPair::generate().unwrap();
        let ca = params.self_signed(&ca_key).unwrap().pem();
        let issuer = Issuer::from_ca_cert_pem(&ca, ca_key).unwrap();
        let mut leaf = CertificateParams::new(vec!["localhost".into()]).unwrap();
        leaf.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        let key = KeyPair::generate().unwrap();
        let leaf = leaf.signed_by(&key, &issuer).unwrap().pem();
        (ca, leaf, key.serialize_pem())
    }
    #[tokio::test]
    #[ignore = "Only the parent TLS test runs this fixture with an isolated native CA environment"]
    async fn provider_native_ca_child_fixture() {
        use axum::{routing::get, Router};
        use std::{net::SocketAddr, time::Duration};
        let _ = rustls::crypto::ring::default_provider().install_default();
        let path = PathBuf::from(std::env::var_os("H_STUDIO_NATIVE_TLS_FIXTURE").unwrap());
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
            fs::read(path.join("server.pem")).unwrap(),
            fs::read(path.join("server-key.pem")).unwrap(),
        )
        .await
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route("/v1/models", get(|| async { "trusted" }));
        let server = tokio::spawn(async move {
            axum_server::from_tcp_rustls(listener, tls)
                .unwrap()
                .serve(app.into_make_service())
                .await
                .unwrap();
        });
        // No add_root_certificate call: this is the app's ordinary native-root
        // client configuration, including the bundled public root set.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .resolve(
                "localhost",
                SocketAddr::from(([127, 0, 0, 1], address.port())),
            )
            .build()
            .unwrap();
        let response = client
            .get(format!("https://localhost:{}/v1/models", address.port()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.text().await.unwrap(), "trusted");
        assert!(
            client
                .get(format!("https://127.0.0.1:{}/v1/models", address.port()))
                .send()
                .await
                .is_err(),
            "Native trust must still validate the requested hostname"
        );
        let (_, untrusted_cert, untrusted_key) = private_tls_identity();
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
            untrusted_cert.into_bytes(),
            untrusted_key.into_bytes(),
        )
        .await
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let untrusted = listener.local_addr().unwrap();
        let server_untrusted = tokio::spawn(async move {
            axum_server::from_tcp_rustls(listener, tls)
                .unwrap()
                .serve(
                    Router::new()
                        .fallback(|| async { "untrusted" })
                        .into_make_service(),
                )
                .await
                .unwrap();
        });
        assert!(
            client
                .get(format!("https://localhost:{}/v1/models", untrusted.port()))
                .send()
                .await
                .is_err(),
            "Untrusted CAs must not be accepted"
        );
        server.abort();
        server_untrusted.abort();
    }
}
