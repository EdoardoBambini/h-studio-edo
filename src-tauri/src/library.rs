use crate::{gguf, settings::Settings};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub quantization: Option<String>,
    pub architecture: Option<String>,
    pub context_length: Option<u64>,
    pub parameter_count: Option<u64>,
    #[serde(rename = "isAuxiliary")]
    pub auxiliary: bool,
    pub split: bool,
    pub exposed: bool,
    pub source_directory: String,
    pub error: Option<String>,
    pub modified_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub models: Vec<LocalModel>,
    pub warnings: Vec<String>,
}

pub fn model_id(path: &Path) -> String {
    let mut h = Sha256::new();
    h.update(path.to_string_lossy().as_bytes());
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let clean: String = name
        .chars()
        .take(100)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{}-{:x}", clean, h.finalize())[..(clean.len() + 13)].to_string()
}

pub fn scan(settings: &Settings) -> ScanResult {
    let mut models = vec![];
    let mut warnings = vec![];
    let mut seen = HashSet::new();
    let mut visited = 0usize;
    let mut header_bytes = 0u64;
    for root in &settings.model_directories {
        let root_path = PathBuf::from(root);
        if !root_path.is_dir() {
            warnings.push(format!("Folder is unavailable: {root}"));
            continue;
        }
        for entry in WalkDir::new(&root_path)
            .follow_links(false)
            .max_depth(12)
            .into_iter()
        {
            visited += 1;
            if visited > 50_000 {
                warnings.push(
                    "Scan stopped after 50,000 filesystem entries; select narrower model folders"
                        .into(),
                );
                return ScanResult { models, warnings };
            }
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    warnings.push(e.to_string());
                    continue;
                }
            };
            let p = entry.path();
            if !p
                .extension()
                .map(|x| x.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false)
            {
                continue;
            }
            // File symlinks (LM Studio imports) are intentionally allowed. Folder
            // symlinks are not followed so cycles never escape the chosen roots.
            let canonical = match p.canonicalize() {
                Ok(p) => p,
                Err(e) => {
                    warnings.push(format!("{}: {e}", p.display()));
                    continue;
                }
            };
            if !canonical.is_file() || !seen.insert(canonical.clone()) {
                continue;
            }
            if models.len() >= 10_000 {
                warnings.push("Stopped after 10,000 models; narrow the selected folders".into());
                break;
            }
            let file = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let lower = file.to_lowercase();
            let auxiliary = ["mmproj", "dflash", "drafter", "mtp-only", "projector"]
                .iter()
                .any(|x| lower.contains(x));
            let split = is_split_gguf(&lower);
            // Subsequent shards are part of the first file, not separate models.
            if split && !lower.contains("-00001-of-") {
                continue;
            }
            let (meta, mut error) = match gguf::read(&canonical) {
                Ok(m) => (m, None),
                Err(e) => (gguf::Metadata::default(), Some(e)),
            };
            header_bytes = header_bytes.saturating_add(if error.is_some() {
                32 * 1024 * 1024
            } else {
                meta.header_bytes
            });
            if header_bytes > 512 * 1024 * 1024 {
                warnings.push("Scan stopped at its 512 MiB aggregate header budget; choose narrower model folders".into());
                return ScanResult { models, warnings };
            }
            let path = canonical.to_string_lossy().to_string();
            let mut size_bytes = canonical.metadata().map(|m| m.len()).unwrap_or(0);
            if split {
                match split_size(&canonical) {
                    Ok(size) => size_bytes = size,
                    Err(e) => error = Some(e),
                }
            }
            let exposed = settings
                .exposed_model_paths
                .iter()
                .any(|s| Path::new(s).canonicalize().ok().as_ref() == Some(&canonical));
            models.push(LocalModel {
                id: model_id(&canonical),
                name: meta
                    .name
                    .unwrap_or_else(|| file.trim_end_matches(".gguf").to_string()),
                path,
                size_bytes,
                quantization: meta.quantization,
                architecture: meta.architecture,
                context_length: meta.context_length,
                parameter_count: meta.parameter_count,
                auxiliary,
                split,
                exposed,
                source_directory: root.clone(),
                error,
                modified_at: canonical
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|v| chrono::DateTime::<chrono::Utc>::from(v).to_rfc3339()),
            });
        }
    }
    models.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    ScanResult { models, warnings }
}

pub fn is_split_gguf(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = match lower.strip_suffix(".gguf") {
        Some(s) => s,
        None => return false,
    };
    let (prefix, count) = match stem.rsplit_once("-of-") {
        Some(s) => s,
        None => return false,
    };
    let index = prefix.rsplit('-').next().unwrap_or_default();
    count.len() == 5
        && index.len() == 5
        && count.chars().all(|c| c.is_ascii_digit())
        && index.chars().all(|c| c.is_ascii_digit())
}

fn split_size(path: &Path) -> Result<u64, String> {
    let file = path
        .file_name()
        .ok_or("Invalid split filename")?
        .to_string_lossy();
    let index = file
        .to_lowercase()
        .rfind("-00001-of-")
        .ok_or("Unrecognized split GGUF filename")?;
    let number = &file[index + 10..];
    let count = number
        .trim_end_matches(".gguf")
        .parse::<u32>()
        .map_err(|_| "Invalid GGUF shard count")?;
    if count == 0 || count > 1024 {
        return Err("Invalid GGUF shard count".into());
    }
    let mut size = 0u64;
    for i in 1..=count {
        let shard = path.with_file_name(format!("{}-{i:05}-of-{count:05}.gguf", &file[..index]));
        let metadata = shard.metadata().map_err(|_| {
            format!(
                "Incomplete split model: missing {}",
                shard.file_name().unwrap_or_default().to_string_lossy()
            )
        })?;
        if !metadata.is_file() || metadata.len() < 24 {
            return Err("A GGUF shard is empty or invalid".into());
        }
        size = size
            .checked_add(metadata.len())
            .ok_or("Model size overflow")?;
    }
    Ok(size)
}

pub fn generate_preset(settings: &Settings) -> Result<String, String> {
    if settings.gpu_layers != "all"
        && settings.gpu_layers != "auto"
        && settings.gpu_layers.parse::<u32>().is_err()
    {
        return Err("GPU layers must be 'all', 'auto', or a non-negative number".into());
    }
    if !(512..=2_097_152).contains(&settings.context_size) {
        return Err("Invalid context size in settings".into());
    }
    let scan = scan(settings);
    let selected: Vec<_> = scan
        .models
        .into_iter()
        .filter(|m| m.exposed && !m.auxiliary && m.error.is_none())
        .collect();
    if selected.is_empty() {
        return Err(
            "Expose at least one valid model from the library before starting the managed runner"
                .into(),
        );
    }
    if selected.len() != settings.exposed_model_paths.len() {
        return Err("An exposed model is missing, duplicated, auxiliary, or invalid; scan the library and correct the selection".into());
    }
    let mut ini = format!("[*]\nctx-size = {}\nn-gpu-layers = {}\nparallel = 1\nmetrics = true\nslots = true\nload-on-startup = false\njinja = true\n",settings.context_size,settings.gpu_layers);
    if !settings.device.is_empty() {
        if settings.device.contains(['\n', '\r']) {
            return Err("Device contains invalid characters".into());
        }
        ini.push_str(&format!("device = {}\n", settings.device));
    }
    for m in selected {
        if m.path.contains(['\n', '\r']) || m.path.contains('=') {
            return Err("Model path cannot contain a newline or '='".into());
        }
        ini.push_str(&format!("\n[{}]\nmodel = {}\n", m.id, m.path));
    }
    Ok(ini)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_split_models_cannot_be_exposed() {
        let root = std::env::temp_dir().join(format!("llama-deck-split-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("test-00001-of-00002.gguf");
        let second = root.join("test-00002-of-00002.gguf");
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        std::fs::write(&first, &header).unwrap();
        let settings = Settings {
            model_directories: vec![root.to_string_lossy().to_string()],
            exposed_model_paths: vec![first.to_string_lossy().to_string()],
            ..Settings::default()
        };
        assert!(scan(&settings).models[0]
            .error
            .as_ref()
            .unwrap()
            .contains("missing"));
        assert!(generate_preset(&settings).is_err());
        std::fs::write(&second, &header).unwrap();
        let result = scan(&settings);
        assert_eq!(result.models.len(), 1);
        assert_eq!(result.models[0].size_bytes, 48);
        assert!(result.models[0].error.is_none());
        assert!(generate_preset(&settings).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
}
