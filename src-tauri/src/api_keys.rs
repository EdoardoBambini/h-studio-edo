//! Named inference credentials. Only SHA-256 hashes are persisted or listed.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Mutex};
use subtle::ConstantTimeEq;
static LOCK: Mutex<()> = Mutex::new(());
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiKeyScope {
    Lan,
    // Read keys from the short-lived remote-key setup without invalidating LAN storage.
    #[serde(rename = "ssh")]
    RetiredSsh,
    #[default]
    Https,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    #[serde(default)]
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
    value.len() == 67 && (value.starts_with("hs_") || value.starts_with("ld_"))
}
fn load(data: &Path) -> Result<Vec<ApiKey>, String> {
    let directory = data.join("remote-access");
    crate::agent_providers::private_directory(&directory)?;
    let path = directory.join("keys.json");
    let mut keys = if path.exists() {
        let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("Invalid API key storage".into());
        }
        crate::agent_providers::protect_path(&path, false)?;
        if metadata.len() > 128 * 1024 {
            return Err("Invalid API key storage".into());
        }
        let saved: Vec<Stored> =
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|_| "Cannot read API keys")?;
        saved
            .into_iter()
            .map(|mut item| {
                item.metadata.hash = item.hash;
                item.metadata
            })
            .collect()
    } else {
        Vec::new()
    };
    let legacy = directory.join("api-key");
    if legacy.exists() {
        let value = std::fs::read_to_string(&legacy).map_err(|e| e.to_string())?;
        if !valid_secret(&value) {
            return Err("Invalid legacy API key".into());
        }
        let hash = digest(&value);
        if !keys.iter().any(|key| key.hash == hash) {
            keys.push(ApiKey {
                scope: ApiKeyScope::Https,
                id: uuid::Uuid::new_v4().to_string(),
                name: "Existing harnesses".into(),
                prefix: value[..11].into(),
                created_at: chrono::Utc::now().to_rfc3339(),
                rotated_at: None,
                hash,
            });
            save(data, &keys)?;
        }
        std::fs::remove_file(legacy).map_err(|e| e.to_string())?;
    }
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
    if scope == ApiKeyScope::RetiredSsh {
        return Err("SSH tunnels use SSH authentication and do not require API keys".into());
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
    fn retired_remote_keys_do_not_break_lan_credentials_or_allow_new_remote_keys() {
        let dir = std::env::temp_dir().join(format!("keys-retired-{}", uuid::Uuid::new_v4()));
        let lan = issue(&dir, ApiKeyScope::Lan, "LAN".into(), None).unwrap();
        let old = issue(&dir, ApiKeyScope::Https, "Old remote".into(), None).unwrap();
        let path = dir.join("remote-access/keys.json");
        let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        saved[1]["metadata"]["scope"] = "ssh".into();
        std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(accepts(&dir, &lan.secret, ApiKeyScope::Lan).unwrap());
        assert!(!accepts(&dir, &old.secret, ApiKeyScope::Lan).unwrap());
        assert_eq!(list(&dir).unwrap().len(), 2);
        assert!(issue(&dir, ApiKeyScope::RetiredSsh, "Remote".into(), None).is_err());
        revoke(&dir, ApiKeyScope::RetiredSsh, &old.key.id).unwrap();
        assert!(accepts(&dir, &lan.secret, ApiKeyScope::Lan).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn scoped_keys_are_hashed_and_cannot_cross_transports_or_management() {
        let dir = std::env::temp_dir().join(format!("keys-{}", uuid::Uuid::new_v4()));
        let a = issue(&dir, ApiKeyScope::Lan, "Laptop".into(), None).unwrap();
        let b = issue(&dir, ApiKeyScope::Https, "Remote".into(), None).unwrap();
        assert_ne!(a.secret, b.secret);
        assert!(accepts(&dir, &a.secret, ApiKeyScope::Lan).unwrap());
        assert!(!accepts(&dir, &a.secret, ApiKeyScope::Https).unwrap());
        assert!(accepts(&dir, &b.secret, ApiKeyScope::Https).unwrap());
        assert!(!accepts(&dir, &b.secret, ApiKeyScope::Lan).unwrap());
        assert_eq!(list_for(&dir, ApiKeyScope::Lan).unwrap().len(), 1);
        assert_eq!(list_for(&dir, ApiKeyScope::Https).unwrap().len(), 1);
        assert!(issue(
            &dir,
            ApiKeyScope::Https,
            "Laptop".into(),
            Some(a.key.id.clone())
        )
        .is_err());
        assert!(revoke(&dir, ApiKeyScope::Https, &a.key.id).is_err());
        assert!(
            !std::fs::read_to_string(dir.join("remote-access/keys.json"))
                .unwrap()
                .contains(&a.secret)
        );
        assert!(!serde_json::to_string(&list(&dir).unwrap())
            .unwrap()
            .contains("hash"));
        let rotated = issue(&dir, ApiKeyScope::Lan, "Laptop".into(), Some(a.key.id)).unwrap();
        assert!(!accepts(&dir, &a.secret, ApiKeyScope::Lan).unwrap());
        assert!(accepts(&dir, &rotated.secret, ApiKeyScope::Lan).unwrap());
        revoke(&dir, ApiKeyScope::Lan, &rotated.key.id).unwrap();
        assert!(!accepts(&dir, &rotated.secret, ApiKeyScope::Lan).unwrap());
        assert!(accepts(&dir, &b.secret, ApiKeyScope::Https).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_shared_credentials_become_https_only() {
        let dir = std::env::temp_dir().join(format!("keys-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("remote-access")).unwrap();
        let old = format!("ld_{}", "a".repeat(64));
        std::fs::write(dir.join("remote-access/api-key"), &old).unwrap();
        assert!(accepts(&dir, &old, ApiKeyScope::Https).unwrap());
        assert!(!accepts(&dir, &old, ApiKeyScope::Lan).unwrap());
        assert!(!dir.join("remote-access/api-key").exists());
        // Previous named-key files had no scope field either.
        let path = dir.join("remote-access/keys.json");
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        saved[0]["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("scope");
        std::fs::write(path, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(accepts(&dir, &old, ApiKeyScope::Https).unwrap());
        assert!(!accepts(&dir, &old, ApiKeyScope::Lan).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
