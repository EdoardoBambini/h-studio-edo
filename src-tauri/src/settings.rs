use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub api_port: u16,
    pub close_to_tray: bool,
    pub runner_path: String,
    pub model_directories: Vec<String>,
    pub download_directory: String,
    pub runner_autostart: bool,
    pub app_autostart: bool,
    pub start_minimized: bool,
    pub context_size: u32,
    pub model_idle_timeout_seconds: u32,
    /// Zero selects the automatic OS headroom policy, not disabled protection.
    pub memory_reserve_mib: u32,
    /// Zero selects total physical RAM minus the OS reserve.
    pub runner_memory_limit_mib: u32,
    /// Zero keeps automatic headroom on each dedicated GPU used by the runner.
    pub vram_reserve_mib: u32,
    /// Zero allows total dedicated VRAM minus the configured GPU reserve.
    pub runner_vram_limit_mib: u32,
    pub gpu_layers: String,
    pub device: String,
    pub amd_vulkan_workaround: bool,
    pub exposed_model_paths: Vec<String>,
    pub model_profiles: Vec<ModelProfile>,
    pub remote_access: RemoteAccessSettings,
    pub lan_access: LanAccessSettings,
    pub ssh_access: SshAccessSettings,
    pub remote_chat: RemoteChatSettings,
    pub runner_before_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot_desktop_startup: Option<DesktopStartup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStartup {
    pub app_autostart: bool,
    pub runner_autostart: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
}
impl DesktopStartup {
    pub fn capture(settings: &Settings) -> Self {
        Self {
            app_autostart: settings.app_autostart,
            runner_autostart: settings.runner_autostart,
            start_minimized: settings.start_minimized,
            close_to_tray: settings.close_to_tray,
        }
    }
    pub fn restore(&self, settings: &mut Settings) {
        settings.app_autostart = self.app_autostart;
        settings.runner_autostart = self.runner_autostart;
        settings.start_minimized = self.start_minimized;
        settings.close_to_tray = self.close_to_tray;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelProfile {
    pub id: String,
    pub api_alias: String,
    pub name: String,
    pub model_path: String,
    pub enabled: bool,
    pub context_size: Option<u32>,
    pub reasoning: String,
    pub reasoning_budget: Option<i32>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u32>,
    pub min_p: Option<f64>,
    pub repeat_penalty: Option<f64>,
    pub gpu_layers: Option<String>,
    pub device: Option<String>,
    pub flash_attention: Option<String>,
    pub fit: Option<String>,
    pub draft: Option<DraftProfile>,
}
impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            api_alias: String::new(),
            name: String::new(),
            model_path: String::new(),
            enabled: true,
            context_size: None,
            reasoning: "auto".into(),
            reasoning_budget: None,
            reasoning_effort: None,
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            repeat_penalty: None,
            gpu_layers: None,
            device: None,
            flash_attention: None,
            fit: None,
            draft: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftProfile {
    pub model_path: String,
    pub spec_type: String,
    pub draft_max: u32,
    pub gpu_layers: Option<String>,
    pub device: Option<String>,
    pub sampling: String,
}
impl Default for DraftProfile {
    fn default() -> Self {
        Self {
            model_path: String::new(),
            spec_type: "draft-dflash".into(),
            draft_max: 4,
            gpu_layers: None,
            device: None,
            sampling: "greedy".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteAccessSettings {
    // Retain legacy addresses and certificate paths for data compatibility, but
    // never reactivate the removed public HTTPS listener from saved settings or IPC.
    #[serde(
        deserialize_with = "retired_https_enabled",
        serialize_with = "serialize_retired_https"
    )]
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    pub advertised_host: String,
    pub certificate_path: String,
    pub private_key_path: String,
}
fn retired_https_enabled<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    let _ = bool::deserialize(deserializer)?;
    Ok(false)
}
fn serialize_retired_https<S: serde::Serializer>(
    _: &bool,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_bool(false)
}
impl Default for RemoteAccessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_address: "0.0.0.0".into(),
            port: 8443,
            advertised_host: String::new(),
            certificate_path: String::new(),
            private_key_path: String::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LanAccessSettings {
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    pub advertised_host: String,
}
impl Default for LanAccessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_address: "0.0.0.0".into(),
            port: 8083,
            advertised_host: String::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SshAccessSettings {
    pub enabled: bool,
    pub port: u16,
}
impl Default for SshAccessSettings {
    fn default() -> Self { Self { enabled: false, port: 8085 } }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", from = "RemoteChatSettingsInput")]
pub struct RemoteChatSettings {
    pub enabled: bool,
    pub tailscale_enabled: bool,
    pub port: u16,
}
// Older versions persisted LAN and Tailscale separately. Preserve an enabled
// Chat remotely switch when either route was enabled, and keep both routes in
// sync for all deserialization paths (desktop, service and settings imports).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RemoteChatSettingsInput {
    enabled: bool,
    tailscale_enabled: bool,
    port: u16,
}
impl Default for RemoteChatSettingsInput {
    fn default() -> Self {
        Self {
            enabled: false,
            tailscale_enabled: false,
            port: 8084,
        }
    }
}
impl From<RemoteChatSettingsInput> for RemoteChatSettings {
    fn from(value: RemoteChatSettingsInput) -> Self {
        let enabled = value.enabled || value.tailscale_enabled;
        Self {
            enabled,
            tailscale_enabled: enabled,
            port: value.port,
        }
    }
}
impl Default for RemoteChatSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 8084,
            tailscale_enabled: false,
        }
    }
}
impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let download = home.join("Llama Deck").join("models");
        let mut directories = vec![download.to_string_lossy().to_string()];
        for path in [
            home.join(".lmstudio/models"),
            home.join(".cache/lm-studio/models"),
        ] {
            if path.is_dir() {
                directories.push(path.to_string_lossy().to_string());
            }
        }
        Self {
            api_port: 8082,
            close_to_tray: false,
            runner_path: String::new(),
            model_directories: directories,
            download_directory: download.to_string_lossy().to_string(),
            runner_autostart: false,
            app_autostart: false,
            start_minimized: false,
            // Profiles inherit this allocation unless explicitly overridden.
            context_size: 32768,
            model_idle_timeout_seconds: 60,
            memory_reserve_mib: 0,
            runner_memory_limit_mib: 0,
            vram_reserve_mib: 0,
            runner_vram_limit_mib: 0,
            gpu_layers: "all".into(),
            device: String::new(),
            amd_vulkan_workaround: false,
            exposed_model_paths: vec![],
            model_profiles: vec![],
            remote_access: RemoteAccessSettings::default(),
            lan_access: LanAccessSettings::default(),
            ssh_access: SshAccessSettings::default(),
            remote_chat: RemoteChatSettings::default(),
            runner_before_login: false,
            boot_desktop_startup: None,
        }
    }
}

impl Settings {
    pub fn effective_profiles(&self) -> Vec<ModelProfile> {
        if !self.model_profiles.is_empty() {
            return self.model_profiles.clone();
        }
        self.exposed_model_paths
            .iter()
            .map(|path| {
                let alias = crate::library::model_id(Path::new(path));
                ModelProfile {
                    id: format!("legacy-{alias}"),
                    api_alias: alias,
                    name: Path::new(path)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    model_path: path.clone(),
                    ..ModelProfile::default()
                }
            })
            .collect()
    }
    pub fn normalize_profiles(&mut self) {
        self.remote_access.enabled = false;
        self.model_profiles = self.effective_profiles();
        let mut paths = std::collections::HashSet::new();
        self.exposed_model_paths = self
            .model_profiles
            .iter()
            .filter(|p| p.enabled)
            .filter_map(|p| {
                if paths.insert(p.model_path.clone()) {
                    Some(p.model_path.clone())
                } else {
                    None
                }
            })
            .collect();
    }
    pub fn validate(&self) -> Result<(), String> {
        validate(self)
    }
}

pub fn load(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    if path.metadata().map_err(|e| e.to_string())?.len() > 2 * 1024 * 1024 {
        return Err("Settings file exceeds the 2 MiB limit".into());
    }
    let content = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut settings: Settings =
        serde_json::from_slice(&content).map_err(|e| format!("Settings file is invalid: {e}"))?;
    settings.normalize_profiles();
    settings.validate()?;
    Ok(settings)
}
pub fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    settings.validate()?;
    let parent = path.parent().ok_or("Settings folder is invalid")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let result = std::fs::rename(&tmp, path).map_err(|e| e.to_string());
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn validate(settings: &Settings) -> Result<(), String> {
    if settings.memory_reserve_mib > 1_048_576 {
        return Err("System memory reserve must be automatic (0) or at most 1,048,576 MiB".into());
    }
    if settings.runner_memory_limit_mib != 0
        && !(256..=1_048_576).contains(&settings.runner_memory_limit_mib)
    {
        return Err(
            "Provider memory limit must be automatic (0) or between 256 and 1,048,576 MiB".into(),
        );
    }
    if settings.vram_reserve_mib > 1_048_576 {
        return Err("GPU memory reserve must be automatic (0) or at most 1,048,576 MiB".into());
    }
    if settings.runner_vram_limit_mib != 0
        && !(256..=1_048_576).contains(&settings.runner_vram_limit_mib)
    {
        return Err(
            "GPU memory limit must be automatic (0) or between 256 and 1,048,576 MiB".into(),
        );
    }
    if settings.model_idle_timeout_seconds > 86400 {
        return Err("Model idle timeout must be between 0 (disabled) and 86400 seconds".into());
    }
    if settings.api_port < 1024 {
        return Err("Use an API port between 1024 and 65535".into());
    }
    if settings.context_size != 0 && !(512..=2_097_152).contains(&settings.context_size) {
        return Err("Context must be model maximum (0) or between 512 and 2,097,152 tokens".into());
    }
    if settings.gpu_layers != "all"
        && settings.gpu_layers != "auto"
        && settings.gpu_layers.parse::<u32>().is_err()
    {
        return Err("GPU layers must be 'all', 'auto', or a non-negative number".into());
    }
    if settings.device.contains(['\n', '\r', '\0']) {
        return Err("Device contains invalid characters".into());
    }
    if !settings.download_directory.is_empty()
        && !Path::new(&settings.download_directory).is_absolute()
    {
        return Err("Download folder must be an absolute path".into());
    }
    if settings
        .model_directories
        .iter()
        .any(|p| !Path::new(p).is_absolute())
    {
        return Err("Model folders must be absolute paths".into());
    }
    if settings.model_directories.len() > 64 {
        return Err("Choose at most 64 model folders".into());
    }
    if settings.model_profiles.len() > 512 {
        return Err("Configure at most 512 model profiles".into());
    }
    let mut aliases = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    for p in settings.effective_profiles() {
        if p.id.is_empty() || p.id.len() > 160 || !ids.insert(p.id.clone()) {
            return Err("Model profile IDs must be present and unique".into());
        }
        if p.api_alias.is_empty()
            || p.api_alias.len() > 160
            || !p
                .api_alias
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            || !aliases.insert(p.api_alias.clone())
        {
            return Err(
                "API aliases must be unique and contain only letters, numbers, '-', '_' or '.'"
                    .into(),
            );
        }
        validate_model_path(&p.model_path)?;
        if let Some(context) = p.context_size {
            if context != 0 && !(512..=2_097_152).contains(&context) {
                return Err(format!(
                    "Profile {} has an invalid context size",
                    p.api_alias
                ));
            }
        }
        if !["on", "off", "auto"].contains(&p.reasoning.as_str()) {
            return Err("Reasoning must be on, off, or auto".into());
        }
        if p.reasoning_budget.is_some_and(|n| n < -1) {
            return Err("Reasoning budget must be -1 or a non-negative number".into());
        }
        if let Some(effort) = &p.reasoning_effort {
            if effort.is_empty()
                || effort.len() > 32
                || !effort
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            {
                return Err("Reasoning effort must be a single model-specific value".into());
            }
        }
        for (label, value, low, high) in [
            ("temperature", p.temperature, 0.0, 10.0),
            ("top P", p.top_p, 0.0, 1.0),
            ("min P", p.min_p, 0.0, 1.0),
            ("repeat penalty", p.repeat_penalty, 0.0, 10.0),
        ] {
            if value.is_some_and(|v| !v.is_finite() || v < low || v > high) {
                return Err(format!("Invalid {label} in profile {}", p.api_alias));
            }
        }
        if let Some(layers) = &p.gpu_layers {
            validate_layers(layers)?;
        }
        if let Some(device) = &p.device {
            validate_line(device)?;
        }
        if let Some(flash) = &p.flash_attention {
            if !["auto", "on", "off"].contains(&flash.as_str()) {
                return Err("Flash attention must be auto, on, or off".into());
            }
        }
        if let Some(fit) = &p.fit {
            if !["on", "off"].contains(&fit.as_str()) {
                return Err("Automatic memory fit must be on or off".into());
            }
        }
        if let Some(d) = &p.draft {
            validate_model_path(&d.model_path)?;
            if d.model_path == p.model_path {
                return Err("Draft and primary model paths must differ".into());
            }
            if !["draft-dflash", "draft-simple"].contains(&d.spec_type.as_str()) {
                return Err("Draft type must be draft-dflash or draft-simple".into());
            }
            if d.draft_max == 0 || d.draft_max > 128 {
                return Err("Draft tokens must be between 1 and 128".into());
            }
            if !["greedy", "probabilistic"].contains(&d.sampling.as_str()) {
                return Err("Draft sampling must be greedy or probabilistic".into());
            }
            if let Some(layers) = &d.gpu_layers {
                validate_layers(layers)?;
            }
            if let Some(device) = &d.device {
                validate_line(device)?;
            }
        }
    }
    let ssh = &settings.ssh_access;
    if ssh.enabled && (ssh.port < 1024 || ssh.port == settings.api_port || ssh.port == settings.lan_access.port || ssh.port == settings.remote_chat.port) {
        return Err("Remote tunnel port must be at least 1024 and different from the other provider ports".into());
    }
    let lan = &settings.lan_access;
    let chat = &settings.remote_chat;
    if chat.port < 1024
        || ((chat.enabled || chat.tailscale_enabled)
            && (chat.port == settings.api_port || chat.port == lan.port))
    {
        return Err(
            "Remote chat needs a port between 1024 and 65535, different from the provider ports"
                .into(),
        );
    }
    if lan.enabled {
        let address: std::net::Ipv4Addr = lan
            .bind_address
            .parse()
            .map_err(|_| "LAN binding must be an IPv4 address")?;
        if !(address.is_unspecified()
            || address.is_private()
            || address.is_loopback()
            || address.is_link_local())
        {
            return Err("LAN HTTP must bind to a private interface".into());
        }
        if lan.port < 1024 || lan.port == settings.api_port {
            return Err("LAN port must be at least 1024 and different from the API port".into());
        }
    }
    Ok(())
}

fn validate_layers(value: &str) -> Result<(), String> {
    if value != "all" && value != "auto" && value.parse::<u32>().is_err() {
        return Err("GPU layers must be all, auto, or a non-negative number".into());
    }
    Ok(())
}
fn validate_line(value: &str) -> Result<(), String> {
    if value.contains(['\n', '\r', '\0']) {
        return Err("Runtime setting contains a newline or null character".into());
    }
    Ok(())
}
fn validate_model_path(path: &str) -> Result<(), String> {
    if !Path::new(path).is_absolute() {
        return Err("Model paths must be absolute".into());
    }
    validate_line(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_tunnel_defaults_off_and_persists_its_own_port() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.ssh_access.enabled);
        assert_eq!(settings.ssh_access.port, 8085);
        settings.ssh_access.enabled = true;
        settings.ssh_access.port = 18085;
        let restored: Settings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert!(restored.ssh_access.enabled);
        assert_eq!(restored.ssh_access.port, 18085);
        for port in [80, settings.api_port, settings.lan_access.port, settings.remote_chat.port] {
            settings.ssh_access.port = port;
            assert!(settings.validate().is_err());
        }
    }
    #[test]
    fn public_https_is_retired_without_removing_legacy_configuration() {
        let legacy = serde_json::json!({"remoteAccess": {
            "enabled":true, "advertisedHost":"models.example", "port":8443,
            "certificatePath":"/old/provider.pem", "privateKeyPath":"/old/provider.key"
        }});
        let settings: Settings = serde_json::from_value(legacy).unwrap();
        assert!(!settings.remote_access.enabled);
        assert_eq!(settings.remote_access.advertised_host, "models.example");
        assert_eq!(settings.remote_access.certificate_path, "/old/provider.pem");
        assert_eq!(settings.remote_access.private_key_path, "/old/provider.key");
        let mut stale = settings.clone();
        stale.remote_access.enabled = true;
        let saved = serde_json::to_value(&stale).unwrap();
        assert_eq!(saved["remoteAccess"]["enabled"], false);
        assert_eq!(
            saved["remoteAccess"]["certificatePath"],
            "/old/provider.pem"
        );
        // Retired listener fields no longer reserve ports or block unrelated settings.
        stale.remote_access.port = stale.api_port;
        stale.remote_access.bind_address = "retired.invalid".into();
        assert!(stale.validate().is_ok());
    }

    #[test]
    fn remote_chat_legacy_routes_migrate_to_one_switch() {
        for input in [
            serde_json::json!({"enabled": true}),
            serde_json::json!({"enabled": false, "tailscaleEnabled": true}),
            serde_json::json!({"enabled": true, "tailscaleEnabled": true}),
        ] {
            let migrated: RemoteChatSettings = serde_json::from_value(input).unwrap();
            assert!(migrated.enabled && migrated.tailscale_enabled);
            assert_eq!(migrated.port, 8084);
            let roundtrip: RemoteChatSettings =
                serde_json::from_value(serde_json::to_value(&migrated).unwrap()).unwrap();
            assert_eq!(roundtrip, migrated);
        }
        let off: RemoteChatSettings = serde_json::from_value(
            serde_json::json!({"enabled": false, "tailscaleEnabled": false, "port": 9084})
        )
        .unwrap();
        assert!(!off.enabled && !off.tailscale_enabled);
        assert_eq!(off.port, 9084);
        let missing: Settings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!missing.remote_chat.enabled && !missing.remote_chat.tailscale_enabled);
    }

    #[test]
    fn app_context_defaults_to_32k_and_explicit_model_limit_survives_reload() {
        assert_eq!(Settings::default().context_size, 32768);
        let root =
            std::env::temp_dir().join(format!("llama-deck-context-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config = root.join("settings.json");
        let settings = Settings {
            context_size: 32768,
            ..Settings::default()
        };
        save(&config, &settings).unwrap();
        assert_eq!(load(&config).unwrap().context_size, 32768);
        let settings = Settings {
            context_size: 0,
            ..settings
        };
        save(&config, &settings).unwrap();
        assert_eq!(load(&config).unwrap().context_size, 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn memory_safety_is_automatic_for_older_settings_and_validated_on_save() {
        let old: Settings =
            serde_json::from_value(serde_json::json!({"contextSize": 8192})).unwrap();
        assert_eq!(old.context_size, 8192);
        assert_eq!(old.memory_reserve_mib, 0);
        assert_eq!(old.runner_memory_limit_mib, 0);
        assert_eq!(old.vram_reserve_mib, 0);
        assert_eq!(old.runner_vram_limit_mib, 0);
        assert!(old.validate().is_ok());
        let mut settings = old;
        settings.memory_reserve_mib = u32::MAX;
        assert!(settings.validate().unwrap_err().contains("reserve"));
        settings.memory_reserve_mib = 2048;
        settings.runner_memory_limit_mib = 128;
        assert!(settings.validate().unwrap_err().contains("limit"));
        settings.runner_memory_limit_mib = 8192;
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["memoryReserveMib"], 2048);
        assert_eq!(saved["runnerMemoryLimitMib"], 8192);
        assert!(settings.validate().is_ok());
        settings.vram_reserve_mib = u32::MAX;
        assert!(settings
            .validate()
            .unwrap_err()
            .contains("GPU memory reserve"));
        settings.vram_reserve_mib = 1024;
        settings.runner_vram_limit_mib = 128;
        assert!(settings
            .validate()
            .unwrap_err()
            .contains("GPU memory limit"));
        settings.runner_vram_limit_mib = 6 * 1024;
        assert!(settings.validate().is_ok());
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["vramReserveMib"], 1024);
        assert_eq!(saved["runnerVramLimitMib"], 6 * 1024);
    }

    #[test]
    fn lan_http_settings_persist_and_reject_public_bindings() {
        let root = std::env::temp_dir().join(format!("ld-lan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        let mut settings = Settings::default();
        settings.lan_access.enabled = true;
        save(&path, &settings).unwrap();
        assert!(load(&path).unwrap().lan_access.enabled);
        settings.lan_access.bind_address = "8.8.8.8".into();
        assert!(settings
            .validate()
            .unwrap_err()
            .contains("private interface"));
        settings.lan_access.bind_address = "0.0.0.0".into();
        settings.lan_access.port = settings.api_port;
        assert!(settings.validate().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_invalid_runtime_configuration_before_persisting() {
        let path =
            std::env::temp_dir().join(format!("llama-deck-settings-{}.json", uuid::Uuid::new_v4()));
        let mut settings = Settings {
            gpu_layers: "all\n[other]".into(),
            ..Settings::default()
        };
        assert!(save(&path, &settings).unwrap_err().contains("GPU layers"));
        assert!(!path.exists());
        settings.gpu_layers = "all".into();
        settings.api_port = 80;
        assert!(save(&path, &settings).is_err());
        assert!(!path.exists());
        settings.api_port = 8082;
        settings.model_idle_timeout_seconds = 86401;
        assert!(save(&path, &settings).is_err());
        settings.model_idle_timeout_seconds = 0;
        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap().api_port, 8082);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_exposure_migrates_to_stable_profiles_without_requiring_model_files() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-migration-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config = root.join("settings.json");
        let unavailable = root
            .join("disconnected-drive/model.gguf")
            .to_string_lossy()
            .to_string();
        std::fs::write(
            &config,
            serde_json::to_vec(
                &serde_json::json!({"exposedModelPaths":[unavailable],"contextSize":65536}),
            )
            .unwrap(),
        )
        .unwrap();
        let migrated = load(&config).unwrap();
        assert_eq!(migrated.model_idle_timeout_seconds, 60);
        assert_eq!(migrated.model_profiles.len(), 1);
        let profile = &migrated.model_profiles[0];
        assert_eq!(
            profile.api_alias,
            crate::library::model_id(Path::new(&unavailable))
        );
        assert!(profile.enabled);
        assert_eq!(profile.context_size, None);
        save(&config, &migrated).unwrap();
        assert_eq!(
            load(&config).unwrap().model_profiles,
            migrated.model_profiles
        );
        assert!(!Path::new(&unavailable).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_duplicate_api_aliases_and_draft_injection() {
        let path = std::env::temp_dir()
            .join("model.gguf")
            .to_string_lossy()
            .to_string();
        let mut settings = Settings {
            model_profiles: vec![
                ModelProfile {
                    id: "a".into(),
                    api_alias: "model".into(),
                    model_path: path.clone(),
                    ..ModelProfile::default()
                },
                ModelProfile {
                    id: "b".into(),
                    api_alias: "model".into(),
                    model_path: path,
                    ..ModelProfile::default()
                },
            ],
            ..Settings::default()
        };
        assert!(settings.validate().unwrap_err().contains("API aliases"));
        settings.model_profiles.pop();
        settings.model_profiles[0].draft = Some(DraftProfile {
            model_path: std::env::temp_dir()
                .join("draft.gguf")
                .to_string_lossy()
                .to_string(),
            spec_type: "draft-dflash\n[other]".into(),
            ..DraftProfile::default()
        });
        assert!(settings.validate().is_err());
    }
}
