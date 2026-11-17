use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Reserved policy value; explicit contexts start at 512 tokens. Zero remains Model limit.
pub const AUTO_CONTEXT: u32 = 1;
pub(crate) const SETTINGS_FILE_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const MAX_DEFAULT_CONFIGURATIONS: usize = 10_000;
pub(crate) const MAX_MODEL_VARIANTS: usize = 512;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MemoryProtectionMode {
    Off,
    Relaxed,
    #[default]
    Balanced,
    Strict,
    Custom,
}
impl MemoryProtectionMode {
    pub fn as_str(self) -> &'static str {
        match self { Self::Off => "off", Self::Relaxed => "relaxed", Self::Balanced => "balanced", Self::Strict => "strict", Self::Custom => "custom" }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VulkanMemoryWorkaround {
    #[default]
    Auto,
    On,
    Off,
}
impl VulkanMemoryWorkaround {
    pub fn as_str(self) -> &'static str {
        match self { Self::Auto => "auto", Self::On => "on", Self::Off => "off" }
    }
}
impl<'de> Deserialize<'de> for VulkanMemoryWorkaround {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Value { Legacy(bool), Mode(String) }
        match Value::deserialize(deserializer)? {
            Value::Legacy(true) => Ok(Self::On),
            Value::Legacy(false) => Ok(Self::Auto),
            Value::Mode(mode) => match mode.as_str() {
                "auto" => Ok(Self::Auto), "on" => Ok(Self::On), "off" => Ok(Self::Off),
                _ => Err(serde::de::Error::custom("Vulkan memory workaround must be auto, on or off")),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub model_configuration_schema: u32,
    pub chat: ChatSettings,
    pub theme: AppTheme,
    pub start_page: StartPage,
    pub api_port: u16,
    pub close_to_tray: bool,
    pub runner_path: String,
    pub model_directories: Vec<String>,
    pub download_directory: String,
    pub runner_autostart: bool,
    pub app_autostart: bool,
    pub start_minimized: bool,
    pub context_size: u32,
    pub max_loaded_models: u32,
    pub model_idle_timeout_seconds: u32,
    pub memory_protection_mode: MemoryProtectionMode,
    /// Custom only: zero selects the automatic OS headroom policy.
    pub memory_reserve_mib: u32,
    /// Custom only: zero selects the layered automatic process RAM budget.
    pub runner_memory_limit_mib: u32,
    /// Custom only: zero keeps automatic headroom on dedicated GPUs.
    pub vram_reserve_mib: u32,
    /// Custom only: zero allows dedicated VRAM minus its effective reserve.
    pub runner_vram_limit_mib: u32,
    pub gpu_layers: String,
    pub device: String,
    pub device_identities: Vec<String>,
    #[serde(alias = "amdVulkanWorkaround")]
    pub vulkan_memory_workaround: VulkanMemoryWorkaround,
    pub cuda_larger_launch_queues: bool,
    pub model_profiles: Vec<ModelProfile>,
    pub image_profiles: Vec<ImageProfile>,
    pub lan_access: LanAccessSettings,
    pub ssh_access: SshAccessSettings,
    pub remote_chat: RemoteChatSettings,
    pub runner_before_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot_desktop_startup: Option<DesktopStartup>,
}

/// Tools and instructions are shared by hChat. Approval, model and reasoning
/// remain conversation choices.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatSettings {
    pub system_prompt: String,
    pub project_files: bool,
    pub edit_files: bool,
    pub shell: bool,
    pub internet: bool,
    pub skills: bool,
    pub integrations: bool,
    pub searxng_url: String,
    pub skill_directories: Vec<String>,
}
impl Default for ChatSettings {
    fn default() -> Self {
        Self { system_prompt: String::new(), project_files: true, edit_files: true,
            shell: true, internet: true, skills: true, integrations: true,
            searxng_url: String::new(), skill_directories: Vec::new() }
    }
}
impl ChatSettings {
    pub(crate) fn apply(&self, config: &mut crate::agent::AgentConfig) {
        config.system_prompt.clone_from(&self.system_prompt);
        config.project_files = self.project_files;
        config.edit_files = self.edit_files;
        config.shell = self.shell;
        config.internet = self.internet;
        config.skills = self.skills;
        config.integrations = self.integrations;
        config.searxng_url.clone_from(&self.searxng_url);
        config.skill_directories.clone_from(&self.skill_directories);
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum StartPage {
    #[default]
    #[serde(alias = "sessions")]
    Overview,
    Agent,
    Library,
    Discover,
    Connections,
    Integrations,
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

impl ImageSize {
    pub(crate) fn validate(self) -> Result<(), String> {
        if [self.width, self.height].into_iter().all(|side| (256..=1536).contains(&side) && side % 64 == 0) {
            Ok(())
        } else {
            Err("Use image dimensions between 256 and 1,536 pixels in multiples of 64.".into())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImageProfile {
    pub id: String,
    #[serde(default)]
    pub is_default: bool,
    pub api_alias: String,
    pub name: String,
    pub image_model_id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_size: Option<ImageSize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelProfile {
    pub id: String,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_directory: Option<String>,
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
    pub device_identities: Vec<String>,
    pub flash_attention: Option<String>,
    pub fit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision_mode: Option<AuxiliaryMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projector_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceleration_mode: Option<AuxiliaryMode>,
    pub draft: Option<DraftProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora: Option<LoraProfile>,
}
impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            is_default: false,
            discovery_directory: None,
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
            device_identities: vec![],
            flash_attention: None,
            fit: None,
            vision_mode: None,
            projector_path: None,
            acceleration_mode: None,
            draft: None,
            lora: None,
        }
    }
}
impl ModelProfile {
    pub fn active_projector(&self) -> Option<&str> {
        self.projector_path.as_deref().filter(|_| self.vision_mode != Some(AuxiliaryMode::Off))
    }

    pub fn active_draft(&self) -> Option<&DraftProfile> {
        self.draft.as_ref().filter(|_| self.acceleration_mode != Some(AuxiliaryMode::Off))
    }

    pub fn active_draft_mut(&mut self) -> Option<&mut DraftProfile> {
        self.draft.as_mut().filter(|_| self.acceleration_mode != Some(AuxiliaryMode::Off))
    }

    pub fn required_files(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.model_path.as_str())
            .chain(self.active_projector())
            .chain(self.active_draft().filter(|draft| !draft.embedded).map(|draft| draft.model_path.as_str()))
            .chain(self.lora.as_ref().map(|lora| lora.model_path.as_str()))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuxiliaryMode {
    Auto,
    Manual,
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LoraProfile {
    pub model_path: String,
    pub scale: f64,
}

impl Default for LoraProfile {
    fn default() -> Self {
        Self { model_path: String::new(), scale: 1.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftProfile {
    pub model_path: String,
    pub spec_type: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub embedded: bool,
    pub draft_max: u32,
    pub gpu_layers: Option<String>,
    pub device: Option<String>,
    pub device_identities: Vec<String>,
    pub sampling: String,
}
impl Default for DraftProfile {
    fn default() -> Self {
        Self {
            model_path: String::new(),
            spec_type: "draft-dflash".into(),
            embedded: false,
            draft_max: 4,
            gpu_layers: None,
            device: None,
            device_identities: vec![],
            sampling: "greedy".into(),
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
    fn default() -> Self { Self { enabled: false, port: 8085,
        } }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteChatSettings {
    pub enabled: bool,
    pub port: u16,
}
impl Default for RemoteChatSettings {
    fn default() -> Self { Self { enabled: false, port: 8084,
        } }
}
impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let download = home.join("hStudio").join("models");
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
            model_configuration_schema: 1,
            chat: ChatSettings::default(),
            theme: AppTheme::System,
            start_page: StartPage::Overview,
            api_port: 8082,
            close_to_tray: false,
            runner_path: String::new(),
            model_directories: directories,
            download_directory: download.to_string_lossy().to_string(),
            runner_autostart: false,
            app_autostart: false,
            start_minimized: false,
            // Profiles inherit this allocation unless explicitly overridden.
            context_size: AUTO_CONTEXT,
            max_loaded_models: 2,
            model_idle_timeout_seconds: 60,
            memory_protection_mode: MemoryProtectionMode::Balanced,
            memory_reserve_mib: 0,
            runner_memory_limit_mib: 0,
            vram_reserve_mib: 0,
            runner_vram_limit_mib: 0,
            gpu_layers: "auto".into(),
            device: String::new(),
            device_identities: vec![],
            vulkan_memory_workaround: VulkanMemoryWorkaround::Auto,
            cuda_larger_launch_queues: false,
            model_profiles: vec![],
            image_profiles: vec![],
            lan_access: LanAccessSettings::default(),
            ssh_access: SshAccessSettings::default(),
            remote_chat: RemoteChatSettings::default(),
            runner_before_login: false,
            boot_desktop_startup: None,
        }
    }
}

impl Settings {
    pub fn memory_protection_enabled(&self) -> bool {
        self.memory_protection_mode != MemoryProtectionMode::Off
    }
    /// Presets keep custom values saved, but never apply those hidden values.
    pub(crate) fn custom_memory_parameters(&self) -> [u32; 4] {
        if self.memory_protection_mode == MemoryProtectionMode::Custom {
            [self.memory_reserve_mib, self.runner_memory_limit_mib, self.vram_reserve_mib, self.runner_vram_limit_mib]
        } else {
            [0; 4]
        }
    }
    pub(crate) fn memory_policy_key(&self) -> (MemoryProtectionMode, [u32; 4]) {
        (self.memory_protection_mode, self.custom_memory_parameters())
    }
    /// Initial native fit margin before a capacity-aware plan is available.
    /// Relaxed's zero is an explicit margin, not the Custom Auto sentinel.
    pub(crate) fn memory_gpu_fit_margin_mib(&self) -> u32 {
        match self.memory_protection_mode {
            MemoryProtectionMode::Strict => 2048,
            MemoryProtectionMode::Relaxed => 0,
            MemoryProtectionMode::Custom if self.vram_reserve_mib != 0 => self.vram_reserve_mib,
            _ => 1024,
        }
    }
    /// Unified memory has no independent user VRAM reserve. Saved dedicated
    /// GPU custom values must not constrain the same RAM pool a second time.
    pub(crate) fn memory_unified_device_margin_mib(&self) -> u32 {
        match self.memory_protection_mode {
            MemoryProtectionMode::Strict => 2048,
            MemoryProtectionMode::Relaxed => 0,
            _ => 1024,
        }
    }
    pub fn effective_profiles(&self) -> Vec<ModelProfile> { self.model_profiles.clone() }
    pub fn validate(&self) -> Result<(), String> {
        validate(self)
    }
}

pub fn load(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    if path.metadata().map_err(|e| e.to_string())?.len() > SETTINGS_FILE_LIMIT as u64 {
        return Err("Settings file exceeds the 16 MiB limit".into());
    }
    use std::io::Read;
    let mut content = Vec::new();
    std::fs::File::open(path).map_err(|error| error.to_string())?
        .take(SETTINGS_FILE_LIMIT as u64 + 1).read_to_end(&mut content).map_err(|error| error.to_string())?;
    if content.len() > SETTINGS_FILE_LIMIT { return Err("Settings file exceeds the 16 MiB limit".into()); }
    let mut value: serde_json::Value = serde_json::from_slice(&content)
        .map_err(|e| format!("Settings file is invalid: {e}"))?;
    if let Some(fields) = value.as_object_mut() {
        if !fields.contains_key("memoryProtectionMode") {
            let legacy_enabled = fields.get("memoryProtectionEnabled").map(|value| value.as_bool()
                .ok_or("Settings file is invalid: memoryProtectionEnabled must be a boolean")).transpose()?;
            let mode = if legacy_enabled == Some(false) {
                "off"
            } else if ["memoryReserveMib", "runnerMemoryLimitMib", "vramReserveMib", "runnerVramLimitMib"]
                .iter().any(|field| fields.get(*field).and_then(serde_json::Value::as_u64).is_some_and(|value| value != 0)) {
                "custom"
            } else {
                "balanced"
            };
            fields.insert("memoryProtectionMode".into(), serde_json::Value::String(mode.into()));
        }
    }
    let settings: Settings = serde_json::from_value(value)
        .map_err(|e| format!("Settings file is invalid: {e}"))?;
    settings.validate()?;
    Ok(settings)
}
pub fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    settings.validate()?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    if bytes.len() > SETTINGS_FILE_LIMIT {
        return Err("Settings file exceeds the 16 MiB limit".into());
    }
    let parent = path.parent().ok_or("Settings folder is invalid")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(
        &tmp,
        bytes,
    )
    .map_err(|e| e.to_string())?;
    let result = std::fs::rename(&tmp, path).map_err(|e| e.to_string());
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn validate(settings: &Settings) -> Result<(), String> {
    if settings.model_configuration_schema != 1 {
        return Err("Unsupported model configuration format. Restart the app and provider from matching builds.".into());
    }
    let mut chat_config = crate::agent::AgentConfig::default();
    settings.chat.apply(&mut chat_config);
    crate::agent::validate_config(&chat_config)?;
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
    if !(1..=16).contains(&settings.max_loaded_models) {
        return Err("Keep between 1 and 16 models loaded".into());
    }
    if settings.context_size != 0 && settings.context_size != AUTO_CONTEXT && !(512..=2_097_152).contains(&settings.context_size) {
        return Err("Context must be Auto, Model limit, or between 512 and 2,097,152 tokens".into());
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
    validate_device_identities(&settings.device_identities)?;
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
    let defaults = settings.model_profiles.iter().filter(|p| p.is_default).count()
        + settings.image_profiles.iter().filter(|p| p.is_default).count();
    let variants = settings.model_profiles.len().saturating_add(settings.image_profiles.len()).saturating_sub(defaults);
    if defaults > MAX_DEFAULT_CONFIGURATIONS || variants > MAX_MODEL_VARIANTS {
        return Err("Configure at most 10,000 models and 512 variants".into());
    }
    let mut aliases = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    let mut default_models = std::collections::HashSet::new();
    for p in settings.effective_profiles() {
        if p.is_default && !default_models.insert(crate::model_configurations::path_identity(&p.model_path)) {
            return Err("Each model can have only one default configuration".into());
        }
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
        if p.vision_mode == Some(AuxiliaryMode::Manual) && p.projector_path.is_none() {
            return Err("Choose a projector for manual vision".into());
        }
        if p.acceleration_mode == Some(AuxiliaryMode::Manual) && p.draft.is_none() {
            return Err("Choose a draft for manual acceleration".into());
        }
        if let Some(path) = &p.projector_path {
            validate_model_path(path)?;
        }
        if let Some(lora) = &p.lora {
            validate_model_path(&lora.model_path)?;
            if lora.model_path == p.model_path || lora.model_path.contains(['#', ';']) {
                return Err("Choose a separate LoRA GGUF whose path does not contain # or ;".into());
            }
            if !(-10.0..=10.0).contains(&lora.scale) || lora.scale == 0.0 {
                return Err("LoRA strength must be between -10 and 10 and cannot be zero".into());
            }
        }
        if let Some(context) = p.context_size {
            if context != 0 && context != AUTO_CONTEXT && !(512..=2_097_152).contains(&context) {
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
        validate_device_identities(&p.device_identities)?;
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
            if d.embedded {
                if d.spec_type != "draft-mtp" || !d.model_path.is_empty() {
                    return Err("Embedded MTP uses the primary GGUF without a separate draft file".into());
                }
            } else {
                validate_model_path(&d.model_path)?;
                if d.model_path == p.model_path {
                    return Err("Draft and primary model paths must differ".into());
                }
            }
            if !["draft-dflash", "draft-dspark", "draft-simple", "draft-mtp", "draft-eagle3"].contains(&d.spec_type.as_str()) {
                return Err("Draft type must be draft-dflash, draft-dspark, draft-simple, draft-mtp, or draft-eagle3"
                        .into(),
                );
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
            validate_device_identities(&d.device_identities)?;
        }
    }
    let mut default_images = std::collections::HashSet::new();
    for profile in &settings.image_profiles {
        if let Some(size) = profile.image_size { size.validate()?; }
        if profile.is_default && !default_images.insert(profile.image_model_id.as_str()) {
            return Err("Each image model can have only one default configuration".into());
        }
        if profile.id.is_empty() || profile.id.len() > 160 || !ids.insert(profile.id.clone()) {
            return Err("Model profile IDs must be present and unique".into());
        }
        if profile.api_alias.is_empty()
            || profile.api_alias.len() > 160
            || !profile.api_alias.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            || !aliases.insert(profile.api_alias.clone())
        {
            return Err("API aliases must be unique and contain only letters, numbers, '-', '_' or '.'".into());
        }
        if profile.image_model_id.len() != 64
            || !profile.image_model_id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err("Choose an installed image model for this profile".into());
        }
        if profile.name.len() > 320 || profile.name.chars().any(char::is_control) {
            return Err("The image profile name must be at most 320 bytes and on one line".into());
        }
    }
    let ssh = &settings.ssh_access;
    if ssh.enabled && (ssh.port < 1024 || ssh.port == settings.api_port || ssh.port == settings.lan_access.port || ssh.port == settings.remote_chat.port) {
        return Err("Remote tunnel port must be at least 1024 and different from the other provider ports".into(),
        );
    }
    let lan = &settings.lan_access;
    let chat = &settings.remote_chat;
    if chat.port < 1024
        || (chat.enabled
            && (chat.port == settings.api_port || chat.port == lan.port))
    {
        return Err(
            "Remote chat needs a port between 1024 and 65535, different from the provider ports"
                .into(),
        );
    }
    if lan.enabled {
        crate::remote::parse_lan_address(&lan.bind_address)
            .map_err(|_| "LAN HTTP must bind to a private interface (IPv4 or unique-local IPv6)")?;
        if !lan.advertised_host.is_empty() {
            let address = crate::remote::parse_lan_address(&lan.advertised_host)?;
            if address.is_unspecified() || address.is_loopback() {
                return Err("The LAN address must identify a private network interface on this computer".into());
            }
        }
        if lan.port < 1024 || lan.port == settings.api_port {
            return Err("LAN port must be at least 1024 and different from the API port".into());
        }
    }
    Ok(())
}

fn validate_device_identities(identities: &[String]) -> Result<(),String> {
    let mut unique=std::collections::HashSet::new();
    if identities.len()>64 || identities.iter().any(|identity|identity.is_empty() || identity.len()>256 || identity.chars().any(char::is_control) || !unique.insert(identity)) {
        return Err("Saved device identities must be unique and contain at most 64 bounded identifiers".into());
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
    fn default_configurations_have_separate_count_and_consistent_storage_limits() {
        let root = std::env::temp_dir().join(format!("hstudio-config-limits-{}", uuid::Uuid::new_v4()));
        let mut settings = Settings::default();
        settings.model_profiles = (0..5000).map(|index| ModelProfile {
            id: format!("default-{index}"), api_alias: format!("default-{index}"),
            model_path: root.join(format!("model-{index}.gguf")).to_string_lossy().into_owned(),
            is_default: true, ..Default::default()
        }).collect();
        settings.validate().unwrap();
        let path = root.join("settings.json");
        save(&path, &settings).unwrap();
        assert!(path.metadata().unwrap().len() > 2 * 1024 * 1024);
        assert_eq!(load(&path).unwrap(), settings);
        let mut duplicate = settings.clone();
        duplicate.model_profiles[1].model_path = duplicate.model_profiles[0].model_path.clone();
        assert!(duplicate.validate().unwrap_err().contains("one default"));
        settings.model_profiles = (0..=MAX_MODEL_VARIANTS).map(|index| ModelProfile {
            id: format!("variant-{index}"), api_alias: format!("variant-{index}"),
            model_path: root.join("model.gguf").to_string_lossy().into_owned(), ..Default::default()
        }).collect();
        assert!(settings.validate().unwrap_err().contains("512 variants"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn appearance_and_start_page_default_and_round_trip_without_runtime_changes() {
        let previous: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(previous.theme, AppTheme::System);
        assert_eq!(previous.start_page, StartPage::Overview);
        for theme in ["system", "light", "dark"] {
            for page in ["overview", "agent", "library", "discover", "sessions", "connections",
            ] {
                let mut value = serde_json::to_value(&previous).unwrap();
                value["theme"] = serde_json::json!(theme);
                value["startPage"] = serde_json::json!(page);
                let next: Settings = serde_json::from_value(value).unwrap();
                next.validate().unwrap();
                assert!(!crate::provider_mutation::runtime_process_settings_changed(&previous, &next));
                assert!(!crate::provider_mutation::catalog_settings_changed(&previous, &next));
                let serialized = serde_json::to_value(next).unwrap();
                assert_eq!(serialized["theme"], theme);
                assert_eq!(serialized["startPage"], if page == "sessions" { "overview" } else { page });
            }
        }
        for page in ["settings", "help", "unknown"] {
            assert!(serde_json::from_value::<Settings>(serde_json::json!({"startPage":page})).is_err());
        }
        assert!(serde_json::from_value::<Settings>(serde_json::json!({"theme":"unknown"})).is_err());
    }
    #[test]
    fn new_downloads_use_the_product_name_without_relocating_existing_models() {
        let defaults = Settings::default();
        let path = Path::new(&defaults.download_directory);
        assert_eq!(path.file_name().unwrap(), "models");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "hStudio");
        let mut configured = defaults;
        configured.download_directory = std::env::temp_dir().join("custom/models").to_string_lossy().into();
        let previous = configured.download_directory.clone();
        assert_eq!(configured.download_directory, previous);
    }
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
        for port in [80, settings.api_port, settings.lan_access.port, settings.remote_chat.port,
        ] {
            settings.ssh_access.port = port;
            assert!(settings.validate().is_err());
        }
    }
    #[test]
    fn remote_chat_uses_one_enabled_flag_for_both_routes() {
        let settings: RemoteChatSettings = serde_json::from_value(serde_json::json!({"enabled":true})).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.port, 8084);
        let value = serde_json::to_value(settings).unwrap();
        assert!(value.get("tailscaleEnabled").is_none());
    }

    #[test]
    fn app_context_defaults_to_auto_and_explicit_model_limit_survives_reload() {
        assert_eq!(Settings::default().context_size, AUTO_CONTEXT);
        let root =
            std::env::temp_dir().join(format!("h-studio-context-{}", uuid::Uuid::new_v4()));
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
    fn automatic_defaults_and_legacy_vulkan_preferences_are_preserved() {
        let defaults = Settings::default();
        assert_eq!(defaults.gpu_layers, "auto");
        assert_eq!(defaults.vulkan_memory_workaround, VulkanMemoryWorkaround::Auto);
        assert_eq!(defaults.max_loaded_models, 2);
        for (value, expected) in [(true, VulkanMemoryWorkaround::On), (false, VulkanMemoryWorkaround::Auto)] {
            let parsed: Settings = serde_json::from_value(serde_json::json!({"amdVulkanWorkaround":value,"contextSize":32768,"gpuLayers":"all"})).unwrap();
            assert_eq!(parsed.vulkan_memory_workaround, expected);
            assert_eq!(parsed.context_size, 32768);
            assert_eq!(parsed.gpu_layers, "all");
            let saved = serde_json::to_value(parsed).unwrap();
            assert!(saved.get("amdVulkanWorkaround").is_none());
            assert_eq!(saved["vulkanMemoryWorkaround"], expected.as_str());
        }
        for mode in ["auto", "on", "off"] {
            let parsed: Settings = serde_json::from_value(serde_json::json!({"vulkanMemoryWorkaround":mode})).unwrap();
            assert_eq!(parsed.vulkan_memory_workaround.as_str(), mode);
            assert!(parsed.validate().is_ok());
        }
        assert!(serde_json::from_value::<Settings>(serde_json::json!({"vulkanMemoryWorkaround":"invalid"})).is_err());
        for count in [0, 17] {
            assert!(Settings { max_loaded_models: count, ..defaults.clone() }.validate().is_err());
        }
    }

    #[test]
    fn memory_safety_defaults_are_automatic_and_validated_on_save() {
        let old: Settings =
            serde_json::from_value(serde_json::json!({"contextSize": 8192})).unwrap();
        assert_eq!(old.context_size, 8192);
        assert!(old.memory_protection_enabled());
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
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["memoryProtectionMode"], "off");
        assert!(saved.get("memoryProtectionEnabled").is_none());
        let restored: Settings = serde_json::from_value(saved).unwrap();
        assert!(!restored.memory_protection_enabled());
        assert_eq!(restored.vram_reserve_mib, 1024);
    }

    #[test]
    fn memory_protection_modes_preserve_saved_custom_values_and_existing_choices() {
        let directory = std::env::temp_dir().join(format!("hstudio-memory-modes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("settings.json");
        let cases = [
            (serde_json::json!({}), MemoryProtectionMode::Balanced),
            (serde_json::json!({"memoryProtectionEnabled":true}), MemoryProtectionMode::Balanced),
            (serde_json::json!({"memoryProtectionEnabled":false,"memoryReserveMib":2048}), MemoryProtectionMode::Off),
            (serde_json::json!({"memoryProtectionEnabled":true,"runnerVramLimitMib":4096}), MemoryProtectionMode::Custom),
            (serde_json::json!({"memoryReserveMib":2048}), MemoryProtectionMode::Custom),
            (serde_json::json!({"memoryProtectionMode":"strict","memoryProtectionEnabled":false,"runnerVramLimitMib":4096}), MemoryProtectionMode::Strict),
        ];
        for (value, expected) in cases {
            std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            let parsed = load(&path).unwrap();
            assert_eq!(parsed.memory_protection_mode, expected);
            save(&path, &parsed).unwrap();
            assert_eq!(load(&path).unwrap(), parsed);
            let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert!(saved.get("memoryProtectionEnabled").is_none());
            if let Some(limit) = value.get("runnerVramLimitMib") {
                assert_eq!(&saved["runnerVramLimitMib"], limit);
            }
        }
        for mode in ["off", "relaxed", "balanced", "strict", "custom"] {
            let parsed: Settings = serde_json::from_value(serde_json::json!({"memoryProtectionMode":mode})).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap()["memoryProtectionMode"], mode);
        }
        std::fs::write(&path, br#"{"memoryProtectionEnabled":"false"}"#).unwrap();
        assert!(load(&path).is_err());
        std::fs::write(&path, br#"{"memoryProtectionMode":"unknown"}"#).unwrap();
        assert!(load(&path).is_err());
        let _ = std::fs::remove_dir_all(directory);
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
            std::env::temp_dir().join(format!("h-studio-settings-{}.json", uuid::Uuid::new_v4()));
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

    #[test]
    fn image_profile_size_defaults_round_trip_and_validate_without_changing_native_inheritance() {
        let mut settings=Settings::default();
        let legacy=serde_json::json!({"id":"image","apiAlias":"image","name":"Image","imageModelId":"a".repeat(64),"enabled":true});
        let profile:ImageProfile=serde_json::from_value(legacy).unwrap();
        assert_eq!(profile.image_size,None);
        settings.image_profiles.push(profile);
        settings.validate().unwrap();
        settings.image_profiles[0].image_size=Some(ImageSize {width:512,height:384});
        settings.validate().unwrap();
        let serialized=serde_json::to_value(&settings).unwrap();
        assert_eq!(serialized["imageProfiles"][0]["imageSize"],serde_json::json!({"width":512,"height":384}));
        let parsed:Settings=serde_json::from_value(serialized).unwrap();
        assert_eq!(parsed.image_profiles[0].image_size,settings.image_profiles[0].image_size);
        for (width,height) in [(0,512),(255,512),(512,385),(1600,512)] {
            settings.image_profiles[0].image_size=Some(ImageSize {width,height});
            assert!(settings.validate().is_err());
        }
        assert!(serde_json::from_value::<ImageSize>(serde_json::json!({"width":512,"height":384,"extra":true})).is_err());
    }
}
