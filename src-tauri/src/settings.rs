use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub gpu_layers: String,
    pub device: String,
    pub amd_vulkan_workaround: bool,
    pub exposed_model_paths: Vec<String>,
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
            close_to_tray: true,
            runner_path: String::new(),
            model_directories: directories,
            download_directory: download.to_string_lossy().to_string(),
            runner_autostart: false,
            app_autostart: false,
            start_minimized: false,
            context_size: 32768,
            gpu_layers: "all".into(),
            device: String::new(),
            amd_vulkan_workaround: false,
            exposed_model_paths: vec![],
        }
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
    serde_json::from_slice(&content).map_err(|e| format!("Settings file is invalid: {e}"))
}
pub fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    if settings.api_port < 1024 {
        return Err("Use an API port between 1024 and 65535".into());
    }
    if !(512..=2_097_152).contains(&settings.context_size) {
        return Err("Context must be between 512 and 2,097,152 tokens".into());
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
    let parent = path.parent().ok_or("Settings folder is invalid")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap().api_port, 8082);
        std::fs::remove_file(path).unwrap();
    }
}
