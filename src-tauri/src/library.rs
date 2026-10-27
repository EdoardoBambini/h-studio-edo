use crate::{gguf, settings::Settings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

#[derive(Debug, Serialize, Deserialize, Clone)]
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
    #[serde(default)]
    pub model_defaults: gguf::ModelDefaults,
    #[serde(default)]
    pub capabilities: gguf::ModelCapabilities,
    #[serde(default)]
    pub memory_metadata: gguf::MemoryMetadata,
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
    let exposed_paths: HashSet<_> = settings
        .effective_profiles()
        .into_iter()
        .filter(|p| p.enabled)
        .filter_map(|p| Path::new(&p.model_path).canonicalize().ok())
        .collect();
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
            let exposed = exposed_paths.contains(&canonical);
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
                model_defaults: meta.model_defaults,
                capabilities: meta.capabilities,
                memory_metadata: meta.memory_metadata,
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
    settings.validate()?;
    let profiles = settings
        .effective_profiles()
        .into_iter()
        .filter(|p| p.enabled)
        .collect::<Vec<_>>();
    if profiles.is_empty() {
        return Err("Expose at least one model profile before starting the API runner".into());
    }
    // Preserve validated GPU allocation; profiles may explicitly override fit and flash.
    let mut ini=format!("[*]\nctx-size = {}\nn-gpu-layers = {}\nparallel = 1\nbatch-size = 512\nubatch-size = 256\ncache-type-k = f16\ncache-type-v = f16\nfit = off\nflash-attn = auto\nmetrics = true\nslots = true\nload-on-startup = false\njinja = true\n",settings.context_size,settings.gpu_layers);
    let timeout = if settings.model_idle_timeout_seconds == 0 {
        -1
    } else {
        i64::from(settings.model_idle_timeout_seconds)
    };
    ini.push_str(&format!("sleep-idle-seconds = {timeout}\n"));
    if !settings.device.is_empty() {
        ini.push_str(&format!("device = {}\n", settings.device));
    }
    // Only configured profiles are inspected. Starting the API never traverses
    // library folders or silently promotes a drafter to a standalone model.
    for p in profiles {
        validate_profile_file(&p.model_path, false)
            .map_err(|e| format!("Profile {}: {e}", p.api_alias))?;
        ini.push_str(&format!(
            "\n[{}]\nmodel = {}\nreasoning = {}\n",
            p.api_alias, p.model_path, p.reasoning
        ));
        if let Some(value) = p.context_size {
            ini.push_str(&format!("ctx-size = {value}\n"));
        }
        if let Some(value) = p.reasoning_budget {
            ini.push_str(&format!("reasoning-budget = {value}\n"));
        }
        if let Some(value) = p.reasoning_effort {
            ini.push_str(&format!("reasoning-effort = {value}\n"));
        }
        if p.reasoning == "off" {
            ini.push_str("reasoning-format = none\n");
        }
        for (key, value) in [
            ("temp", p.temperature),
            ("top-p", p.top_p),
            ("min-p", p.min_p),
            ("repeat-penalty", p.repeat_penalty),
        ] {
            if let Some(value) = value {
                ini.push_str(&format!("{key} = {value}\n"));
            }
        }
        if let Some(value) = p.top_k {
            ini.push_str(&format!("top-k = {value}\n"));
        }
        if let Some(value) = p.gpu_layers {
            ini.push_str(&format!("n-gpu-layers = {value}\n"));
        }
        if let Some(value) = p.device {
            ini.push_str(&format!("device = {value}\n"));
        }
        if let Some(value) = &p.flash_attention {
            ini.push_str(&format!("flash-attn = {value}\n"));
        }
        if let Some(value) = p.fit {
            ini.push_str(&format!("fit = {value}\n"));
        }
        if let Some(d) = p.draft {
            validate_profile_file(&d.model_path, true)
                .map_err(|e| format!("Draft for {}: {e}", p.api_alias))?;
            if Path::new(&d.model_path).canonicalize().ok()
                == Path::new(&p.model_path).canonicalize().ok()
            {
                return Err("Draft and primary paths resolve to the same file".into());
            }
            ini.push_str(&format!("spec-type = {}\nmodel-draft = {}\nspec-draft-n-max = {}\nspec-draft-sampling = {}\n",d.spec_type,d.model_path,d.draft_max,d.sampling));
            if d.spec_type == "draft-dflash" && p.flash_attention.is_none() {
                ini.push_str("flash-attn = on\n");
            }
            if let Some(value) = d.gpu_layers {
                ini.push_str(&format!("spec-draft-ngl = {value}\n"));
            }
            if let Some(value) = d.device {
                ini.push_str(&format!("spec-draft-device = {value}\n"));
            }
        } else {
            ini.push_str("spec-type = none\n");
        }
    }
    Ok(ini)
}
fn validate_profile_file(path: &str, allow_auxiliary: bool) -> Result<(), String> {
    let path = Path::new(path);
    if !path.is_file() {
        return Err(format!("Model is unavailable: {}", path.display()));
    }
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if !allow_auxiliary
        && [
            "mmproj",
            "dflash",
            "draft",
            "drafter",
            "mtp-only",
            "projector",
        ]
        .iter()
        .any(|part| name.contains(part))
    {
        return Err("Auxiliary weights must be paired with a primary profile".into());
    }
    if is_split_gguf(&name) {
        split_size(path)?;
    }
    gguf::read(path).map(|_| ())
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

    #[test]
    fn profiles_preserve_api_aliases_and_pair_draft_inside_one_section() {
        use crate::settings::{DraftProfile, ModelProfile};
        let root =
            std::env::temp_dir().join(format!("llama-deck-profiles-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let main = root.join("primary.gguf");
        let draft = root.join("dflash.gguf");
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        std::fs::write(&main, &header).unwrap();
        std::fs::write(&draft, &header).unwrap();
        let settings = Settings {
            model_directories: vec![root
                .join("unavailable-library")
                .to_string_lossy()
                .to_string()],
            model_profiles: vec![
                ModelProfile {
                    id: "baseline".into(),
                    api_alias: "qwen3.8-local".into(),
                    model_path: main.to_string_lossy().to_string(),
                    context_size: Some(65536),
                    ..ModelProfile::default()
                },
                ModelProfile {
                    id: "fast".into(),
                    api_alias: "qwen3.8-dflash".into(),
                    model_path: main.to_string_lossy().to_string(),
                    context_size: Some(32768),
                    reasoning: "on".into(),
                    temperature: Some(0.6),
                    flash_attention: Some("on".into()),
                    fit: Some("off".into()),
                    gpu_layers: Some("all".into()),
                    draft: Some(DraftProfile {
                        model_path: draft.to_string_lossy().to_string(),
                        device: Some("Vulkan0".into()),
                        ..DraftProfile::default()
                    }),
                    ..ModelProfile::default()
                },
            ],
            ..Settings::default()
        };
        let ini = generate_preset(&settings).unwrap();
        assert!(ini.contains("batch-size = 512\nubatch-size = 256\ncache-type-k = f16\ncache-type-v = f16\nfit = off\nflash-attn = auto"));
        assert!(ini.contains("sleep-idle-seconds = 60"));
        let mut never_sleep = settings.clone();
        never_sleep.model_idle_timeout_seconds = 0;
        assert!(generate_preset(&never_sleep)
            .unwrap()
            .contains("sleep-idle-seconds = -1"));
        assert!(ini.contains("[qwen3.8-local]"));
        assert!(ini.contains("[qwen3.8-dflash]"));
        assert!(!ini.contains("[dflash]"));
        let fast = ini.split("[qwen3.8-dflash]").nth(1).unwrap();
        assert!(fast.contains("ctx-size = 32768"));
        assert!(fast.contains("spec-type = draft-dflash"));
        assert!(fast.contains("spec-draft-device = Vulkan0"));
        assert!(fast.contains("spec-draft-n-max = 4"));
        assert!(fast.contains("flash-attn = on"));
        assert!(fast.contains("fit = off"));
        assert!(fast.contains(&format!("model-draft = {}", draft.display())));
        assert!(!root.join("unavailable-library").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
