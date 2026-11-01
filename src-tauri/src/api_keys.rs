//! Named inference credentials. Only SHA-256 hashes are persisted or listed.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Mutex};
use subtle::ConstantTimeEq;
static LOCK: Mutex<()> = Mutex::new(());
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiKeyScope {
    #[default]
    Lan,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub scope: ApiKeyScope,
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub created_at: String,
    #[serde(default)]
    pub rotated_at: Option<String>,
    #[serde(default, skip_serializing)]
    hash: String,
}
#[derive(Serialize, Deserialize)]
struct Stored {
    metadata: ApiKey,
    hash: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssuedKey {
    pub key: ApiKey,
    pub secret: String,
}
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn valid_secret(value: &str) -> bool {
    value.len() == 67 && value.starts_with("hs_") && value[3..].bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn load(data: &Path) -> Result<Vec<ApiKey>, String> {
    let directory = data.join("remote-access");
    crate::agent_providers::private_directory(&directory)?;
    let path = directory.join("keys.json");
    let keys = if path.exists() {
        let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("Invalid API key storage".into());
        }
        crate::agent_providers::protect_path(&path, false)?;
        if metadata.len() > 128 * 1024 {
            return Err("Invalid API key storage".into());
        }
        let saved: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|_| "Cannot read API keys")?;
        // A shared credential catalog may contain scopes this endpoint does not
        // support. They never authorize LAN requests or require an import step.
        saved.into_iter()
            .filter(|item| item["metadata"]["scope"].as_str() == Some("lan"))
            .map(|item| {
                let mut item: Stored = serde_json::from_value(item).map_err(|_| "Cannot read LAN API keys")?;
                if item.hash.len() != 64 || !item.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err("Invalid LAN API key hash".to_string());
                }
                item.metadata.hash = item.hash.to_ascii_lowercase();
                Ok(item.metadata)
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };
    Ok(keys)
}
fn save(data: &Path, keys: &[ApiKey]) -> Result<(), String> {
    let saved = keys
        .iter()
        .map(|key| Stored {
            metadata: key.clone(),
            hash: key.hash.clone(),
        })
        .collect::<Vec<_>>();
    crate::remote::secure_write(
        &data.join("remote-access/keys.json"),
        &serde_json::to_vec(&saved).map_err(|e| e.to_string())?,
    )
}
pub fn list(data: &Path) -> Result<Vec<ApiKey>, String> {
    let _guard = LOCK.lock().map_err(|_| "API keys unavailable")?;
    load(data)
}
pub fn list_for(data: &Path, scope: ApiKeyScope) -> Result<Vec<ApiKey>, String> {
    Ok(list(data)?
        .into_iter()
        .filter(|key| key.scope == scope)
        .collect())
}
pub fn issue(
    data: &Path,
    scope: ApiKeyScope,
    name: String,
    id: Option<String>,
) -> Result<IssuedKey, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("Enter a key name of 1–80 characters".into());
    }
    let _guard = LOCK.lock().map_err(|_| "API keys unavailable")?;
    let mut keys = load(data)?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let secret = format!(
        "hs_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let key = if let Some(id) = id {
        let key = keys
            .iter_mut()
            .find(|key| key.id == id && key.scope == scope)
            .ok_or("API key no longer exists")?;
        key.hash = digest(&secret);
        key.prefix = secret[..11].into();
        key.rotated_at = Some(chrono::Utc::now().to_rfc3339());
        key.clone()
    } else {
        if keys.iter().filter(|key| key.scope == scope).count() >= 64 {
            return Err("Delete an unused key before creating another".into());
        }
        let key = ApiKey {
            scope,
            id: uuid::Uuid::new_v4().to_string(),
            name,
            prefix: secret[..11].into(),
            created_at: chrono::Utc::now().to_rfc3339(),
            rotated_at: None,
            hash: digest(&secret),
        };
        keys.push(key.clone());
        key
    };
    save(data, &keys)?;
    Ok(IssuedKey { key, secret })
}
pub fn revoke(data: &Path, scope: ApiKeyScope, id: &str) -> Result<(), String> {
    let _guard = LOCK.lock().map_err(|_| "API keys unavailable")?;
    let mut keys = load(data)?;
    if !keys.iter().any(|key| key.id == id && key.scope == scope) {
        return Err("API key no longer exists".into());
    }
    keys.retain(|key| key.id != id || key.scope != scope);
    save(data, &keys)
}
pub fn accepts(data: &Path, value: &str, scope: ApiKeyScope) -> Result<bool, String> {
    if !valid_secret(value) {
        return Ok(false);
    }
    let candidate = digest(value);
    let keys = list(data)?;
    Ok(keys.iter().fold(false, |valid, key| {
        (key.scope == scope && bool::from(candidate.as_bytes().ct_eq(key.hash.as_bytes()))) | valid
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_scopes_are_not_authorized_and_do_not_corrupt_lan_keys() {
        let dir = std::env::temp_dir().join(format!("keys-{}", uuid::Uuid::new_v4()));
        let key = issue(&dir, ApiKeyScope::Lan, "Laptop".into(), None).unwrap();
        let path = dir.join("remote-access/keys.json");
        let mut catalog: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut unknown = catalog[0].clone();
        unknown["metadata"]["scope"] = "unsupported-provider".into();
        catalog.push(unknown);
        let original = serde_json::to_vec(&catalog).unwrap();
        std::fs::write(&path, &original).unwrap();
        assert_eq!(list(&dir).unwrap().len(), 1);
        assert!(accepts(&dir, &key.secret, ApiKeyScope::Lan).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), original, "Passive reads never rewrite the catalog");
        catalog[0]["hash"] = "corrupt".into();
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).unwrap();
        assert!(list(&dir).err().unwrap().contains("hash"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn named_lan_keys_are_hashed_rotatable_and_revocable() {
        let dir = std::env::temp_dir().join(format!("keys-{}", uuid::Uuid::new_v4()));
        let first = issue(&dir, ApiKeyScope::Lan, "Laptop".into(), None).unwrap();
        let other = issue(&dir, ApiKeyScope::Lan, "Other".into(), None).unwrap();
        assert!(accepts(&dir, &first.secret, ApiKeyScope::Lan).unwrap());
        assert!(!accepts(&dir, "invalid", ApiKeyScope::Lan).unwrap());
        assert!(!accepts(&dir, &format!("hs_{}", "z".repeat(64)), ApiKeyScope::Lan).unwrap());
        assert!(!std::fs::read_to_string(dir.join("remote-access/keys.json")).unwrap().contains(&first.secret));
        assert!(!serde_json::to_string(&list_for(&dir, ApiKeyScope::Lan).unwrap()).unwrap().contains("hash"));
        let rotated = issue(&dir, ApiKeyScope::Lan, "Laptop".into(), Some(first.key.id)).unwrap();
        assert!(!accepts(&dir, &first.secret, ApiKeyScope::Lan).unwrap());
        assert!(accepts(&dir, &rotated.secret, ApiKeyScope::Lan).unwrap());
        revoke(&dir, ApiKeyScope::Lan, &rotated.key.id).unwrap();
        assert!(!accepts(&dir, &rotated.secret, ApiKeyScope::Lan).unwrap());
        assert!(accepts(&dir, &other.secret, ApiKeyScope::Lan).unwrap());
        assert!(revoke(&dir, ApiKeyScope::Lan, "missing").is_err());
        assert!(issue(&dir, ApiKeyScope::Lan, " ".into(), None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
