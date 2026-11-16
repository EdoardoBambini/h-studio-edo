use crate::{
    gguf,
    settings::{ModelProfile, Settings, AUTO_CONTEXT},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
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
    #[serde(default)]
    pub role: gguf::ModelRole,
    #[serde(default)]
    pub role_source: String,
    #[serde(default)]
    pub tensor_count: u64,
    #[serde(default)]
    pub tensor_info_complete: bool,
    #[serde(default)]
    pub compatibility_error: Option<String>,
    pub split: bool,
    pub exposed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_configuration_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configuration_ids: Vec<String>,
    pub source_directory: String,
    pub error: Option<String>,
    pub modified_at: Option<String>,
    #[serde(default)]
    pub download_sha256: Option<String>,
    #[serde(default)]
    pub marketplace_source_id: Option<String>,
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

/// Fields published by the provider catalogue, independent of discovery order
/// and UI-only configuration annotations. Scans refresh this view from headers.
pub(crate) fn catalog_metadata(models: &[LocalModel]) -> std::collections::BTreeMap<&str, serde_json::Value> {
    models.iter().map(|model| (model.path.as_str(), serde_json::json!({
        "architecture":model.architecture, "quantization":model.quantization,
        "context":model.context_length, "parameters":model.parameter_count,
        "embedding":model.memory_metadata.embedding_length,
        "capabilities":model.capabilities, "defaults":model.model_defaults,
        "role":model.role, "error":model.error,
    }))).collect()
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
fn is_incomplete_split_directory(name: &str) -> bool {
    name.strip_prefix(".hstudio-split-")
        .and_then(|name| name.strip_suffix(".partial"))
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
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
        if root_path.components().any(|component| component.as_os_str() == crate::downloads::images::ROOT_DIR) {
            continue;
        }
        if !root_path.is_dir() {
            warnings.push(format!("Folder is unavailable: {root}"));
            continue;
        }
        for entry in WalkDir::new(&root_path)
            .follow_links(false)
            .max_depth(12)
            .into_iter()
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                !entry.file_type().is_dir()
                    || (name != crate::downloads::images::ROOT_DIR
                        && !is_incomplete_split_directory(&name))
            })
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
            let split = is_split_gguf(&lower);
            // Subsequent shards are part of the first file, not separate models.
            if split && !lower.contains("-00001-of-") {
                continue;
            }
            let (mut meta, mut error) = match gguf::read(&canonical) {
                Ok(m) => (m, None),
                Err(e) => (gguf::Metadata::default(), Some(e)),
            };
            if split && error.is_none() {
                match model_files(&canonical).and_then(|files| {
                    for shard in files.iter().skip(1) {
                        let next = gguf::read(shard)?;
                        next.validate_weight_span(
                            shard.metadata().map_err(|error| error.to_string())?.len(),
                        )?;
                        meta.header_bytes = meta.header_bytes.saturating_add(next.header_bytes);
                        if meta.header_bytes > 512 * 1024 * 1024 {
                            return Err(
                                "Split GGUF headers exceed the 512 MiB aggregate scan budget"
                                    .into(),
                            );
                        }
                        meta.memory_metadata
                            .merge_tensor_footprint(&next.memory_metadata);
                        if meta.compatibility_error.is_none() {
                            meta.compatibility_error = next.compatibility_error;
                        }
                    }
                    meta.finalize_split_role();
                    Ok(())
                }) {
                    Ok(()) => {}
                    Err(e) => {
                        error = Some(e);
                        meta.memory_metadata.tensor_data_bytes = None;
                        meta.memory_metadata.tensor_footprint_complete = false;
                    }
                }
            }
            let auxiliary = meta.role.is_auxiliary()
                || error.is_some() && gguf::filename_role(&file).is_auxiliary();
            header_bytes = header_bytes.saturating_add(if error.is_some() {
                32 * 1024 * 1024
            } else {
                meta.header_bytes
            });
            if header_bytes > 512 * 1024 * 1024 {
                warnings.push("Scan stopped at its 512 MiB aggregate header budget; choose narrower model folders".into());
                return ScanResult { models, warnings };
            }
            if error.is_none() {
                error = meta.compatibility_error.clone().or_else(|| {
                    meta.validate_weight_span(
                        canonical.metadata().map(|value| value.len()).unwrap_or(0),
                    )
                    .err()
                });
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
            let provenance = read_download_receipt(&canonical, size_bytes);
            models.push(LocalModel {
                id: model_id(&canonical),
                name: meta
                    .name
                    .unwrap_or_else(|| file[..file.len() - 5].to_string()),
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
                role: meta.role,
                role_source: meta.role_source,
                tensor_count: meta.tensor_count,
                tensor_info_complete: meta.tensor_info_complete,
                compatibility_error: meta.compatibility_error,
                split,
                exposed,
                default_configuration_id: None,
                configuration_ids: vec![],
                source_directory: root.clone(),
                error,
                download_sha256: provenance.as_ref().map(|receipt| receipt.sha256.clone()),
                marketplace_source_id: provenance.and_then(|receipt| receipt.source_id),
                modified_at: canonical
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|v| chrono::DateTime::<chrono::Utc>::from(v).to_rfc3339()),
            });
        }
    }
    models.sort_by_key(|model| model.name.to_lowercase());
    ScanResult { models, warnings }
}

/// Receipts are provenance hints, not a substitute for rehashing modified files.
fn download_receipt(path: &Path, size: u64) -> Option<String> {
    read_download_receipt(path, size).map(|receipt| receipt.sha256)
}
struct DownloadReceipt {
    sha256: String,
    source_id: Option<String>,
}
fn read_download_receipt(path: &Path, size: u64) -> Option<DownloadReceipt> {
    let receipt = path.with_extension("gguf.source.json");
    let meta = std::fs::symlink_metadata(&receipt).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(receipt).ok()?).ok()?;
    if value["sizeBytes"].as_u64()? != size {
        return None;
    }
    let sha = value["sha256"].as_str()?;
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let source_id = value["marketplaceSourceId"]
        .as_str()
        .filter(|id| crate::downloads::valid_source_id(id))
        .or_else(|| (value["source"] == "Hugging Face").then_some("huggingface"));
    Some(DownloadReceipt {
        sha256: sha.to_ascii_lowercase(),
        source_id: source_id.map(str::to_owned),
    })
}

pub fn local_download_match(
    models: &[LocalModel],
    directory: &Path,
    repo: &str,
    file: &str,
    size: u64,
    sha: &str,
) -> Option<(String, &'static str)> {
    let destination = directory.join(repo.replace('/', "--")).join(file);
    if let Ok(meta) = destination.metadata() {
        if meta.is_file() {
            let matching_size = meta.len() == size;
            let receipt = download_receipt(&destination, meta.len());
            let matching_receipt = receipt
                .as_ref()
                .is_none_or(|stored| stored.eq_ignore_ascii_case(sha));
            return Some((
                destination.to_string_lossy().into(),
                if matching_size && matching_receipt {
                    "destination"
                } else {
                    "destination-conflict"
                },
            ));
        }
    }
    models
        .iter()
        .filter(|m| !m.split && m.size_bytes == size)
        .find_map(|m| {
            let path = Path::new(&m.path);
            let matching = match &m.download_sha256 {
                Some(source_sha) if source_sha.eq_ignore_ascii_case(sha) => Some("receipt"),
                Some(_) => None,
                None if path.file_name() == Path::new(file).file_name() => Some("name-size"),
                None => None,
            }?;
            let meta = path.metadata().ok()?;
            if !meta.is_file() || meta.len() != size {
                return None;
            }
            Some((m.path.clone(), matching))
        })
}

pub fn annotate_downloads(
    files: &mut serde_json::Value,
    models: &[LocalModel],
    directory: &Path,
    repo: &str,
) {
    if let Some(files) = files.as_array_mut() {
        for file in files {
            let matching = if file["splitFiles"].is_array() {
                crate::downloads::annotate_split_download(file, models, directory, repo)
            } else {
                file["name"]
                    .as_str()
                    .zip(file["sizeBytes"].as_u64())
                    .zip(file["sha256"].as_str())
                    .and_then(|((name, size), sha)| {
                        local_download_match(models, directory, repo, name, size, sha)
                    })
            };
            if let Some((path, kind)) = matching {
                file["localPath"] = path.into();
                file["localMatch"] = kind.into();
            }
        }
    }
}

pub fn model_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    if !is_split_gguf(&path.to_string_lossy()) {
        return Ok(vec![path.to_owned()]);
    }
    let file = path
        .file_name()
        .ok_or("Invalid split filename")?
        .to_string_lossy();
    let lower = file.to_ascii_lowercase();
    let index = lower
        .rfind("-00001-of-")
        .ok_or("Unrecognized split GGUF filename")?;
    let count = lower[index + 10..]
        .strip_suffix(".gguf")
        .ok_or("Invalid GGUF extension")?
        .parse::<u32>()
        .map_err(|_| "Invalid GGUF shard count")?;
    if count == 0 || count > 1024 {
        return Err("Invalid GGUF shard count".into());
    }
    // Preserve the original case and Unicode bytes on case-sensitive volumes.
    Ok((1..=count)
        .map(|i| path.with_file_name(format!("{}-{i:05}{}", &file[..index], &file[index + 6..])))
        .collect())
}

/// Rename on the same filesystem first. A failed settings transaction restores
/// every original name; only a committed deletion unlinks the staged files.
pub struct StagedDeletion {
    files: Vec<(PathBuf, PathBuf)>,
    committed: bool,
}
impl StagedDeletion {
    pub fn validate(
        model: &LocalModel,
        expected_size: u64,
        expected_modified: &Option<String>,
    ) -> Result<Vec<PathBuf>, String> {
        if model.size_bytes != expected_size || &model.modified_at != expected_modified {
            return Err("The model changed. Refresh its information before deleting".into());
        }
        let paths = model_files(Path::new(&model.path))?;
        let mut total = 0u64;
        for path in &paths {
            let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if !meta.is_file() || path.canonicalize().map_err(|e| e.to_string())? != *path {
                return Err("The model path changed or is not a regular file".into());
            }
            total = total.checked_add(meta.len()).ok_or("Model size overflow")?;
        }
        let modified = std::fs::metadata(&model.path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|v| chrono::DateTime::<chrono::Utc>::from(v).to_rfc3339());
        if total != expected_size || &modified != expected_modified {
            return Err("The model file changed. Scan the library again before deleting".into());
        }
        Ok(paths)
    }
    pub fn prepare(
        model: &LocalModel,
        expected_size: u64,
        expected_modified: &Option<String>,
    ) -> Result<Self, String> {
        let paths = Self::validate(model, expected_size, expected_modified)?;
        let mut staged = Self {
            files: Vec::new(),
            committed: false,
        };
        for original in paths {
            let hidden = original.with_extension(format!("gguf.deleting-{}", uuid::Uuid::new_v4()));
            if let Err(error) = std::fs::rename(&original, &hidden) {
                let rollback = staged.rollback().err().unwrap_or_default();
                return Err(format!("Cannot delete model: {error}. {rollback}"));
            }
            staged.files.push((original, hidden));
        }
        Ok(staged)
    }
    fn restore(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        for (original, hidden) in self.files.iter().rev() {
            if original.symlink_metadata().is_ok() {
                warnings.push(format!(
                    "Restore blocked because {} exists. The original model remains at {}",
                    original.display(),
                    hidden.display()
                ));
            } else if let Err(error) = std::fs::rename(hidden, original) {
                warnings.push(format!(
                    "Could not restore {} from {}: {error}",
                    original.display(),
                    hidden.display()
                ));
            }
        }
        warnings
    }
    pub fn rollback(mut self) -> Result<(), String> {
        let warnings = self.restore();
        self.committed = true;
        if warnings.is_empty() {
            Ok(())
        } else {
            Err(warnings.join("; "))
        }
    }
    pub fn finish(mut self) -> Vec<String> {
        self.committed = true;
        let mut warnings = Vec::new();
        for (original, hidden) in &self.files {
            if let Err(e) = std::fs::remove_file(hidden) {
                warnings.push(format!(
                    "Model removed from library, but disk cleanup failed for {}: {e}",
                    hidden.display()
                ));
            }
            let receipt = original.with_extension("gguf.source.json");
            if receipt.is_file()
                && std::fs::symlink_metadata(&receipt)
                    .is_ok_and(|m| m.is_file() && m.len() <= 16384)
            {
                if let Err(e) = std::fs::remove_file(&receipt) {
                    warnings.push(format!("Could not remove download receipt: {e}"));
                }
            }
        }
        warnings
    }
}
impl Drop for StagedDeletion {
    fn drop(&mut self) {
        if !self.committed {
            for warning in self.restore() {
                eprintln!("{warning}");
            }
        }
    }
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
    let mut size = 0u64;
    for shard in model_files(path)? {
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

/// Resolve an explicit allocation without inventing a model limit. Auto is
/// unknown until the engine reports its fitted context; zero means Model limit.
pub fn profile_context_size(
    profile: &ModelProfile,
    default_context: u32,
    model_context: Option<u64>,
) -> Option<u32> {
    let configured = profile.context_size.unwrap_or(default_context);
    if configured == AUTO_CONTEXT { return None; }
    if configured != 0 {
        // App defaults fit the selected model; an explicit profile override is
        // preserved for users deliberately configuring extended context.
        return Some(if profile.context_size.is_none() {
            model_context
                .filter(|value| *value > 0)
                .map(|maximum| u64::from(configured).min(maximum) as u32)
                .unwrap_or(configured)
        } else {
            configured
        });
    }
    model_context
        .filter(|value| *value > 0 && *value <= i32::MAX as u64)
        .map(|value| value as u32)
}

pub fn profile_context_is_auto(profile: &ModelProfile, default_context: u32) -> bool {
    profile.context_size.unwrap_or(default_context) == AUTO_CONTEXT
}

pub fn profile_memory_fit_enabled(profile: &ModelProfile, settings: &Settings) -> bool {
    profile.fit.as_deref() != Some("off") &&
        (profile_context_is_auto(profile, settings.context_size) || profile.gpu_layers.as_deref().unwrap_or(&settings.gpu_layers) == "auto")
}

pub fn read_profile_context_size(profile: &ModelProfile, default_context: u32) -> Option<u32> {
    // Explicit overrides need no disk access. GGUF reads are bounded to metadata,
    // and failure remains unknown until the native engine reports its allocation.
    if profile.context_size.is_some_and(|context| context != 0) {
        return profile_context_size(profile, default_context, None);
    }
    let maximum = gguf::read(Path::new(&profile.model_path))
        .ok()
        .and_then(|header| header.context_length);
    profile_context_size(profile, default_context, maximum)
}

/// File availability is independent from configuration validity. A stale
/// saved reference must not prevent the provider serving unrelated models.
pub(crate) fn profile_files_available(profile: &ModelProfile) -> bool {
    profile.required_files().all(|path| {
        let Ok(files) = model_files(Path::new(path)) else { return false; };
        let mut tensors = 0u64;
        for file in files {
            let Ok(header) = gguf::read_metadata(&file, false) else { return false; };
            if !header.tensor_info_complete || header.compatibility_error.is_some()
                || !file.metadata().is_ok_and(|metadata| header.validate_weight_span(metadata.len()).is_ok()) { return false; }
            tensors = tensors.saturating_add(header.tensor_count);
        }
        // Metadata-only split members are valid when another complete member
        // supplies weights; a standalone header with no tensors is not a model.
        tensors > 0
    })
}

/// Runtime projection is separate from API visibility. Hidden configurations
/// are still usable by hChat, but unavailable hidden files must not prevent an
/// unrelated exposed model from starting. Saved configuration is never pruned.
pub(crate) fn runtime_profiles(settings: &Settings) -> Result<Vec<ModelProfile>, String> {
    settings.validate()?;
    let roots: HashSet<_> = settings.model_directories.iter().map(|path| crate::model_configurations::path_identity(path)).collect();
    let sources: HashMap<_, _> = settings.model_profiles.iter().filter(|profile| profile.is_default)
        .filter_map(|profile| profile.discovery_directory.as_ref().map(|source| (crate::model_configurations::path_identity(&profile.model_path), crate::model_configurations::path_identity(source))))
        .collect();
    let mut probe = settings.clone();
    probe.model_profiles.clear(); probe.image_profiles.clear();
    let mut profiles = Vec::new();
    for profile in settings.effective_profiles() {
        let source = sources.get(&crate::model_configurations::path_identity(&profile.model_path)).cloned()
            .or_else(|| profile.discovery_directory.as_ref().map(|source| crate::model_configurations::path_identity(source)));
        if source.as_ref().is_some_and(|source| !source.is_dir() || !roots.contains(source)) { continue; }
        if !profile_files_available(&profile) { continue; }
        let exposed = profile.enabled;
        let mut runtime = profile;
        runtime.enabled = true;
        if !exposed {
            if validated_profile_metadata(&runtime.model_path, false, runtime.lora.is_some())
                .is_ok_and(|header| header.role == gguf::ModelRole::Unknown) { continue; }
            probe.model_profiles.clear(); probe.model_profiles.push(runtime.clone());
            // Hidden configurations with incompatible settings remain saved
            // for correction. Exposed configurations retain actionable option
            // errors once their complete files are available.
            if generate_preset(&probe).is_err() { continue; }
        }
        profiles.push(runtime);
    }
    Ok(profiles)
}

pub(crate) fn runtime_settings(settings: &Settings) -> Result<Settings, String> {
    let mut runtime = settings.clone();
    runtime.model_profiles = runtime_profiles(settings)?;
    Ok(runtime)
}

/// User configuration preflight, before any provider process or failure state.
pub fn enabled_profiles(settings: &Settings) -> Result<Vec<ModelProfile>, String> {
    let profiles = settings
        .effective_profiles()
        .into_iter()
        .filter(|p| p.enabled)
        .collect::<Vec<_>>();
    if profiles.is_empty() {
        Err("Expose at least one model profile before starting the API provider".into())
    } else {
        Ok(profiles)
    }
}

pub(crate) fn profile_uses_cpu_auto_context(profile: &ModelProfile, settings: &Settings) -> bool {
    profile_context_is_auto(profile, settings.context_size)
        && profile.gpu_layers.as_deref().unwrap_or(&settings.gpu_layers) == "0"
}

fn validate_vision_projector(path: &str) -> Result<(), String> {
    let file = Path::new(path);
    let size = file.metadata().ok().filter(|file| file.is_file())
        .ok_or_else(|| format!("Vision projector is unavailable: {}", file.display()))?.len();
    let header = gguf::read(file)?;
    if is_split_gguf(path) || header.split_count.is_some_and(|count| count > 1) {
        return Err("The runtime requires the vision projector in a single GGUF file".into());
    }
    if header.role != gguf::ModelRole::Projector || header.capabilities.image_input != Some(true) {
        return Err("Select a GGUF projector with a vision encoder".into());
    }
    if let Some(error) = header.compatibility_error {
        return Err(error);
    }
    header.validate_weight_span(size)
}

pub(crate) fn profile_image_input(profile: &ModelProfile) -> bool {
    profile.active_projector().is_some_and(|path| validate_vision_projector(path).is_ok())
}

fn lora_preset(primary: &gguf::Metadata, adapter: &crate::settings::LoraProfile) -> Result<(&'static str, String), String> {
    let path = Path::new(&adapter.model_path);
    let bytes = path.metadata().ok().filter(|metadata| metadata.is_file())
        .ok_or("The LoRA adapter file is unavailable")?.len();
    let metadata = gguf::read_metadata(path, true)?;
    if is_split_gguf(&adapter.model_path) || metadata.split_count.is_some_and(|count| count > 1) {
        return Err("The runtime requires the LoRA adapter in a single GGUF file".into());
    }
    if metadata.role != gguf::ModelRole::Adapter || metadata.role_source != "gguf.type"
        || metadata.adapter_type.as_deref() != Some("lora")
    {
        return Err("Choose a GGUF LoRA adapter".into());
    }
    if primary.architecture.is_none() || metadata.architecture != primary.architecture {
        return Err("The LoRA adapter architecture does not match the primary model".into());
    }
    if let Some(error) = metadata.compatibility_error {
        return Err(error);
    }
    metadata.validate_weight_span(bytes)?;
    validate_lora_dimensions(&primary.tensor_dimensions, &metadata.tensor_dimensions)?;
    let (key, value) = if adapter.scale == 1.0 {
        ("lora", adapter.model_path.clone())
    } else {
        let path = scaled_lora_path(&adapter.model_path)?;
        ("lora-scaled", format!("{path}:{}", adapter.scale))
    };
    if value.contains(['#', ';', '\n', '\r', '\0']) {
        return Err("The LoRA path contains characters that the runtime cannot use".into());
    }
    let value = if value.contains([',', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    };
    Ok((key, value))
}

fn validate_lora_dimensions(
    primary: &HashMap<String, [u64; 4]>,
    adapter: &HashMap<String, [u64; 4]>,
) -> Result<(), String> {
    let mut has_weights = false;
    for (name, a) in adapter {
        if let Some(base) = name.strip_suffix(".lora_a") {
            has_weights = true;
            let b = adapter.get(&format!("{base}.lora_b"))
                .ok_or_else(|| format!("The LoRA adapter is missing the tensor paired with {name}"))?;
            let embedding = base.ends_with("token_embd.weight");
            let (dimensions, rank) = if embedding { ([b[1], a[1]], a[0]) } else { ([a[0], b[1]], a[1]) };
            // Some tensors are synthesized by the runtime (e.g. tied output
            // embeddings). Only reject shapes we can compare directly.
            if rank != b[0] || primary.get(base).is_some_and(|shape| shape[..2] != dimensions) {
                return Err(format!("The LoRA tensor dimensions do not match {base} in the primary model"));
            }
        } else if let Some(base) = name.strip_suffix(".lora_b") {
            if !adapter.contains_key(&format!("{base}.lora_a")) {
                return Err(format!("The LoRA adapter is missing the tensor paired with {name}"));
            }
        } else if !name.ends_with("_norm.weight") {
            return Err(format!("The LoRA adapter contains an unsupported tensor: {name}"));
        }
    }
    if !has_weights {
        return Err("The LoRA adapter has no weight pairs".into());
    }
    Ok(())
}

fn scaled_lora_path(path: &str) -> Result<String, String> {
    if !path.contains(':') {
        return Ok(path.into());
    }
    // llama.cpp's scaled-adapter parser uses a colon separator. Resolve
    // ordinary Windows drive paths to the equivalent volume GUID path.
    #[cfg(windows)]
    {
        if let Some(path) = windows_volume_path(Path::new(path)) {
            if !path.contains(':') {
                return Ok(path);
            }
        }
    }
    Err("Use LoRA strength 1 or move this adapter to a path the runtime can use with custom strength".into())
}

#[cfg(windows)]
fn windows_volume_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    let canonical = path.canonicalize().ok()?;
    let canonical = canonical.as_os_str();
    let canonical_text = canonical.to_str()?;
    if !canonical_text.contains(':') {
        return Some(canonical_text.into());
    }
    let path: Vec<u16> = canonical.encode_wide().chain(std::iter::once(0)).collect();
    let mut mount = vec![0u16; 32_768];
    let mut volume = [0u16; 128];
    // The vectors are NUL-terminated and remain allocated for both calls.
    if unsafe { GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) } == 0
        || unsafe { GetVolumeNameForVolumeMountPointW(mount.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) } == 0
    {
        return None;
    }
    let from_wide = |text: &[u16]| String::from_utf16(&text[..text.iter().position(|&c| c == 0)?]).ok();
    let mount = from_wide(&mount)?;
    let volume = from_wide(&volume)?;
    let suffix = canonical_text.get(mount.len()..)?;
    canonical_text.get(..mount.len())?.eq_ignore_ascii_case(&mount).then(|| format!("{volume}{suffix}"))
}

pub fn generate_preset(settings: &Settings) -> Result<String, String> {
    generate_preset_with_auto_device(settings, None)
}

pub(crate) fn generate_preset_with_auto_device(settings: &Settings, auto_device: Option<&str>) -> Result<String, String> {
    settings.validate()?;
    let profiles = enabled_profiles(settings)?;
    // Native fit leaves a GPU margin where allocation parameters are automatic;
    // explicit context/layer choices remain explicit. Load admission checks
    // the memory budget even if a profile disables native fitting.
    // Disabled protection restores the engine's ordinary fit margin.
    let unified_backend = |device: &str| device.split(',').any(|id| {
        let id = id.trim().to_ascii_lowercase();
        id.starts_with("mtl") || id.starts_with("metal")
    });
    let global_device = if settings.device.is_empty() { auto_device.unwrap_or("") } else { &settings.device };
    let fit_headroom = if unified_backend(global_device) { settings.memory_unified_device_margin_mib() } else { settings.memory_gpu_fit_margin_mib() };
    let global_context = if settings.context_size == AUTO_CONTEXT { 0 } else { settings.context_size };
    let global_fit = if settings.context_size == AUTO_CONTEXT || settings.gpu_layers == "auto" { "on" } else { "off" };
    let mut ini=format!("[*]\nctx-size = {}\nn-gpu-layers = {}\nparallel = 1\nbatch-size = 512\nubatch-size = 256\ncache-type-k = f16\ncache-type-v = f16\nfit = {}\nfit-target = {}\nflash-attn = auto\nmetrics = true\nslots = true\nload-on-startup = false\nmmproj-auto = false\njinja = true\nskip-chat-parsing = false\n",global_context,settings.gpu_layers,global_fit,fit_headroom);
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
        let cpu_auto_context = profile_uses_cpu_auto_context(&p, settings);
        let original_device = p.device.as_deref().filter(|value| !value.is_empty())
            .unwrap_or_else(|| if settings.device.is_empty() {auto_device.unwrap_or("")} else {&settings.device}).to_owned();
        let primary = validated_profile_metadata(&p.model_path, false, p.lora.is_some())
            .map_err(|e| format!("Profile {}: {e}", p.api_alias))?;
        ini.push_str(&format!(
            "\n[{}]\nmodel = {}\nreasoning = {}\n",
            p.api_alias, p.model_path, p.reasoning
        ));
        if let Some(path) = p.active_projector() {
            validate_vision_projector(path)
                .map_err(|error| format!("Vision projector for {}: {error}", p.api_alias))?;
            // Global presets disable implicit projector discovery while
            // allowing an explicitly chosen projector for this profile.
            ini.push_str(&format!("mmproj-auto = true\nmmproj = {path}\n"));
            if original_device == "none" || p.gpu_layers.as_deref().unwrap_or(&settings.gpu_layers) == "0" {
                ini.push_str("mmproj-offload = false\n");
            }
        }
        if let Some(adapter) = &p.lora {
            let (key, value) = lora_preset(&primary, adapter)
                .map_err(|error| format!("LoRA for {}: {error}", p.api_alias))?;
            ini.push_str(&format!("{key} = {value}\n"));
        }
        let profile_margin = if unified_backend(&original_device) { settings.memory_unified_device_margin_mib() } else { settings.memory_gpu_fit_margin_mib() };
        if profile_margin != fit_headroom { ini.push_str(&format!("fit-target = {profile_margin}\n")); }
        // Resolve each profile independently. Zero asks the engine to derive
        // its maximum if a usable limit is absent from our header inspection.
        let context =
            profile_context_size(&p, settings.context_size, primary.context_length).unwrap_or(0);
        ini.push_str(&format!("ctx-size = {context}\n"));
        // Explicit --ctx-size 0 disables reduction in llama.cpp. Restore its
        // ordinary fit floor only for our distinct Auto policy; Model limit
        // stays fixed even when its header could not provide a numeric limit.
        let context_floor = if profile_context_is_auto(&p, settings.context_size) { 4096 } else { i32::MAX as u32 };
        let fit = if profile_memory_fit_enabled(&p, settings) { "on" } else { "off" };
        ini.push_str(&format!("fit-ctx = {context_floor}\nfit = {fit}\n"));
        if let Some(value) = p.reasoning_budget {
            ini.push_str(&format!("reasoning-budget = {value}\n"));
        }
        if let Some(value) = &p.reasoning_effort {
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
        if let Some(value) = &p.gpu_layers {
            ini.push_str(&format!("n-gpu-layers = {value}\n"));
        }
        if cpu_auto_context {
            // Zero offloaded layers is CPU placement. Explicitly select CPU so
            // native fit measures host context instead of an unused GPU pool.
            ini.push_str("device = none\n");
        } else if let Some(value) = &p.device {
            ini.push_str(&format!("device = {value}\n"));
        }
        if let Some(value) = &p.flash_attention {
            ini.push_str(&format!("flash-attn = {value}\n"));
        }
        if let Some(d) = p.active_draft() {
            ini.push_str(&format!("spec-type = {}\nspec-draft-n-max = {}\nspec-draft-sampling = {}\n", d.spec_type, d.draft_max, d.sampling));
            if d.embedded {
                if primary.capabilities.embedded_mtp != Some(true) {
                    return Err(format!("Profile {} has no verified embedded MTP weights", p.api_alias));
                }
                // llama.cpp creates the MTP context from the primary GGUF
                // when the method is enabled without a separate draft path.
                continue;
            }
            let draft = validated_profile_metadata(&d.model_path, true, false)
                .map_err(|e| format!("Draft for {}: {e}", p.api_alias))?;
            if Path::new(&d.model_path).canonicalize().ok() == Path::new(&p.model_path).canonicalize().ok() {
                return Err("Draft and primary paths resolve to the same file".into());
            }
            gguf::validate_draft_compatibility(&primary, &draft, &d.spec_type)
                .map_err(|e| format!("Draft for {}: {e}", p.api_alias))?;
            ini.push_str(&format!("model-draft = {}\n", d.model_path));
            if matches!(d.spec_type.as_str(), "draft-dflash" | "draft-dspark") && p.flash_attention.is_none() {
                ini.push_str("flash-attn = on\n");
            }
            if d.spec_type == "draft-dspark" && !draft.draft_metadata.dspark_has_confidence_head {
                ini.push_str("spec-draft-p-min = 0\n");
            }
            if let Some(value) = &d.gpu_layers {
                ini.push_str(&format!("spec-draft-ngl = {value}\n"));
            }
            if let Some(value) = d.device.as_deref().filter(|value| !value.is_empty()) {
                ini.push_str(&format!("spec-draft-device = {value}\n"));
            } else if cpu_auto_context && !original_device.is_empty() {
                // Preserve the draft's previous inheritance before pinning
                // only the main model to CPU. Saved choices remain unchanged.
                ini.push_str(&format!("spec-draft-device = {original_device}\n"));
            }
        } else {
            ini.push_str("spec-type = none\n");
        }
    }
    Ok(ini)
}
#[cfg(test)]
fn validate_profile_file(path: &str, allow_auxiliary: bool) -> Result<(), String> {
    validated_profile_metadata(path, allow_auxiliary, false).map(|_| ())
}
fn validated_profile_metadata(
    path: &str,
    allow_auxiliary: bool,
    retain_dimensions: bool,
) -> Result<gguf::Metadata, String> {
    let path = Path::new(path);
    if !path.is_file() {
        return Err(format!("Model is unavailable: {}", path.display()));
    }
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let files = if is_split_gguf(&name) {
        model_files(path)?
    } else {
        vec![path.to_path_buf()]
    };
    let mut first = None;
    let mut header_bytes = 0u64;
    for (index, file) in files.iter().enumerate() {
        let metadata = gguf::read_metadata(file, retain_dimensions)?;
        header_bytes = header_bytes.saturating_add(metadata.header_bytes);
        if header_bytes > 512 * 1024 * 1024 {
            return Err("Split GGUF headers exceed the 512 MiB aggregate scan budget".into());
        }
        if let Some(error) = &metadata.compatibility_error {
            return Err(error.clone());
        }
        if index == 0 {
            if metadata.role == gguf::ModelRole::Embedding {
                return Err("Embedding and encoder models cannot be used in generative chat profiles or as speculative draft models".into());
            }
            if !allow_auxiliary && metadata.role.is_auxiliary() {
                return Err("Auxiliary weights must be paired with a primary profile; select the complete language model for this profile".into());
            }
            if allow_auxiliary
                && matches!(
                    metadata.role,
                    gguf::ModelRole::Projector | gguf::ModelRole::Adapter
                )
            {
                return Err(
                    "Projector and adapter weights cannot be used as a speculative draft model"
                        .into(),
                );
            }
            metadata
                .validate_weight_span(file.metadata().map_err(|error| error.to_string())?.len())?;
            first = Some(metadata);
        } else if let Some(first) = &mut first {
            metadata
                .validate_weight_span(file.metadata().map_err(|error| error.to_string())?.len())?;
            first
                .memory_metadata
                .merge_tensor_footprint(&metadata.memory_metadata);
            first.tensor_dimensions.extend(metadata.tensor_dimensions);
        }
    }
    let mut first = first.ok_or_else(|| "The model has no GGUF files".to_string())?;
    if files.len() > 1 {
        first.finalize_split_role();
    }
    if !allow_auxiliary && first.role.is_auxiliary() {
        return Err("Auxiliary weights must be paired with a primary profile; select the complete language model for this profile".into());
    }
    Ok(first)
}

/// Minimal valid weight span for fake-engine tests. No architecture or model
/// role is declared, so automatic discovery does not promote it to a model.
#[cfg(test)]
pub(crate) fn test_gguf_descriptor() -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec(); bytes.extend(3u32.to_le_bytes());
    bytes.extend(1u64.to_le_bytes()); bytes.extend(0u64.to_le_bytes());
    let name = b"test.weight"; bytes.extend((name.len() as u64).to_le_bytes()); bytes.extend(name);
    bytes.extend(1u32.to_le_bytes()); bytes.extend(1u64.to_le_bytes());
    bytes.extend(0u32.to_le_bytes()); bytes.extend(0u64.to_le_bytes());
    bytes.resize(bytes.len().div_ceil(32) * 32 + 4, 0); bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lora_weights_check_direct_targets_and_each_tensor_pair() {
        let base = "blk.0.attn_q.weight";
        let a = format!("{base}.lora_a");
        let b = format!("{base}.lora_b");
        let primary = HashMap::from([(base.into(), [8, 16, 1, 1])]);
        let mut adapter = HashMap::from([(a, [8, 2, 1, 1]), (b.clone(), [2, 16, 1, 1])]);
        assert!(validate_lora_dimensions(&primary, &adapter).is_ok());
        adapter.insert(b.clone(), [2, 32, 1, 1]);
        assert!(validate_lora_dimensions(&primary, &adapter).unwrap_err().contains("dimensions"));
        adapter.remove(&b);
        assert!(validate_lora_dimensions(&primary, &adapter).unwrap_err().contains("missing"));
    }

    #[test]
    fn only_owned_incomplete_split_staging_directories_are_hidden() {
        let owned = format!(".hstudio-split-{}.partial", "a".repeat(64));
        assert!(is_incomplete_split_directory(&owned));
        assert!(!is_incomplete_split_directory(".models"));
        assert!(!is_incomplete_split_directory(
            ".hstudio-split-custom.partial"
        ));
        assert!(!is_incomplete_split_directory(
            &owned.replace(".partial", "")
        ));
        assert!(!is_incomplete_split_directory(&format!("{owned}.backup")));
    }
    fn tensor_header(kind: u32, arch: Option<&str>) -> Vec<u8> {
        tensor_header_with_vision(kind, arch, None)
    }
    fn tensor_header_with_vision(kind: u32, arch: Option<&str>, vision: Option<bool>) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        bytes.extend((u64::from(arch.is_some()) + u64::from(vision.is_some())).to_le_bytes());
        let text = |text: &str| {
            let mut b = (text.len() as u64).to_le_bytes().to_vec();
            b.extend(text.as_bytes());
            b
        };
        if let Some(arch) = arch {
            bytes.extend(text("general.architecture"));
            bytes.extend(8u32.to_le_bytes());
            bytes.extend(text(arch));
        }
        if let Some(vision) = vision {
            bytes.extend(text("clip.has_vision_encoder"));
            bytes.extend(7u32.to_le_bytes());
            bytes.push(u8::from(vision));
        }
        bytes.extend(text("blk.0.ffn_down.weight"));
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(32u64.to_le_bytes());
        bytes.extend(kind.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        // The profile preflight now verifies the real tensor payload span.
        // A Q4_0 row of32 elements encodes18 bytes; reserve32 including padding.
        let header = bytes.len().div_ceil(32) * 32;
        bytes.resize(header + 32, 0);
        bytes
    }
    #[test]
    fn hidden_valid_configurations_run_locally_but_missing_hidden_files_do_not_block_startup() {
        let (root, _) = deletion_fixture();
        let valid = root.join("valid.gguf");
        std::fs::write(&valid, tensor_header(2, Some("llama"))).unwrap();
        let mut settings = Settings { model_profiles: vec![
            ModelProfile { id:"visible".into(), api_alias:"visible".into(), model_path:valid.to_string_lossy().into(), ..Default::default() },
            ModelProfile { id:"private".into(), api_alias:"private".into(), model_path:valid.to_string_lossy().into(), enabled:false, ..Default::default() },
            ModelProfile { id:"offline".into(), api_alias:"offline".into(), model_path:root.join("missing.gguf").to_string_lossy().into(), enabled:false, ..Default::default() },
        ], ..Default::default() };
        let runtime = runtime_settings(&settings).unwrap();
        assert_eq!(runtime.model_profiles.iter().map(|p| p.api_alias.as_str()).collect::<Vec<_>>(), vec!["visible", "private"]);
        let ini = generate_preset(&runtime).unwrap();
        assert!(ini.contains("[private]")); assert!(!ini.contains("[offline]"));
        assert!(!settings.model_profiles[1].enabled); assert_eq!(settings.model_profiles.len(), 3);
        assert_eq!(crate::model_api::catalog(&settings)["data"].as_array().unwrap().len(), 1);
        settings.model_profiles[2].enabled = true;
        assert_eq!(runtime_profiles(&settings).unwrap().len(), 2, "a stale exposed reference must not stop unrelated models");
        // Valid files with an invalid model pairing remain an actionable
        // configuration error, rather than being silently corrected.
        settings.model_profiles[0].vision_mode = Some(crate::settings::AuxiliaryMode::Manual);
        settings.model_profiles[0].projector_path = Some(valid.to_string_lossy().into());
        assert!(generate_preset(&runtime_settings(&settings).unwrap()).unwrap_err().contains("projector"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn discovered_defaults_and_variants_suspend_together_without_losing_identity() {
        let (root, _) = deletion_fixture();
        let path = root.join("managed.gguf"); let bytes = tensor_header(2, Some("llama"));
        std::fs::write(&path, &bytes).unwrap();
        let main = ModelProfile { id:"managed-main".into(), api_alias:"managed-main".into(), is_default:true,
            discovery_directory:Some(root.to_string_lossy().into()), model_path:path.to_string_lossy().into(), ..Default::default() };
        let variant = ModelProfile { id:"managed-variant".into(), api_alias:"managed-variant".into(), is_default:false,
            discovery_directory:None, enabled:false, ..main.clone() };
        let mut settings = Settings { model_directories:vec![root.to_string_lossy().into()], model_profiles:vec![main, variant], ..Default::default() };
        let ids = settings.model_profiles.iter().map(|p|p.id.clone()).collect::<Vec<_>>();
        assert_eq!(runtime_profiles(&settings).unwrap().len(), 2);
        settings.model_directories.clear(); assert!(runtime_profiles(&settings).unwrap().is_empty());
        settings.model_directories.push(root.to_string_lossy().into());
        std::fs::remove_file(&path).unwrap(); assert!(runtime_profiles(&settings).unwrap().is_empty());
        std::fs::write(&path, bytes).unwrap(); assert_eq!(runtime_profiles(&settings).unwrap().len(), 2);
        assert_eq!(settings.model_profiles.iter().map(|p|p.id.clone()).collect::<Vec<_>>(), ids);
        assert!(settings.model_profiles[0].enabled); assert!(!settings.model_profiles[1].enabled);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn incompatible_renamed_weights_are_reported_and_rejected_before_startup() {
        let (root, _) = deletion_fixture();
        let path = root.join("renamed.gguf");
        std::fs::write(&path, tensor_header(33, Some("llama"))).unwrap();
        let settings = Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Default::default()
        };
        let models = scan(&settings).models;
        let bad = models
            .iter()
            .find(|m| m.path == path.canonicalize().unwrap().to_string_lossy())
            .unwrap();
        assert!(bad.error.as_deref().unwrap().contains("Q4_0_8_8"));
        assert!(validate_profile_file(&path.to_string_lossy(), false)
            .unwrap_err()
            .contains("Q4_0_8_8"));
        assert!(validate_profile_file(&path.to_string_lossy(), true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn compatibility_preflight_checks_later_split_shards() {
        let (root, _) = deletion_fixture();
        let first = root.join("model-00001-of-00002.gguf");
        let second = root.join("model-00002-of-00002.gguf");
        std::fs::write(&first, tensor_header(2, Some("llama"))).unwrap();
        std::fs::write(&second, tensor_header(33, Some("llama"))).unwrap();
        assert!(validate_profile_file(&first.to_string_lossy(), false)
            .unwrap_err()
            .contains("Q4_0_8_8"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn image_input_is_advertised_only_with_a_valid_explicit_vision_projector() {
        let (root, _) = deletion_fixture();
        let base = root.join("model.gguf");
        let projector = root.join("renamed projector.gguf");
        let audio = root.join("mmproj-audio.gguf");
        std::fs::write(&base, tensor_header(2, Some("llama"))).unwrap();
        std::fs::write(&projector, tensor_header_with_vision(2, Some("clip"), Some(true))).unwrap();
        std::fs::write(&audio, tensor_header_with_vision(2, Some("clip"), Some(false))).unwrap();
        let profile = ModelProfile {
            id: "model".into(),
            api_alias: "model".into(),
            model_path: base.to_string_lossy().into(),
            ..Default::default()
        };
        let mut settings = Settings {
            model_profiles: vec![profile],
            ..Default::default()
        };
        let preset = generate_preset(&settings).unwrap();
        assert!(preset.contains("mmproj-auto = false"));
        assert!(!preset.contains("mmproj ="));
        assert_eq!(crate::model_api::catalog(&settings)["data"][0]["architecture"]["input_modalities"],
            serde_json::json!(["text"]));

        settings.model_profiles[0].projector_path = Some(projector.to_string_lossy().into());
        let preset = generate_preset(&settings).unwrap();
        assert!(preset.contains(&format!("mmproj-auto = true\nmmproj = {}", projector.display())));
        let entry = &crate::model_api::catalog(&settings)["data"][0];
        assert_eq!(entry["architecture"]["input_modalities"], serde_json::json!(["text", "image"]));
        assert_eq!(entry["architecture"]["output_modalities"], serde_json::json!(["text"]));
        assert_eq!(entry["h_studio"]["model"]["capabilities"]["imageInput"], true);

        settings.model_profiles[0].projector_path = Some(audio.to_string_lossy().into());
        assert!(!profile_image_input(&settings.model_profiles[0]));
        assert!(generate_preset(&settings).unwrap_err().contains("vision encoder"));

        let profile = &mut settings.model_profiles[0];
        profile.vision_mode = Some(crate::settings::AuxiliaryMode::Off);
        profile.acceleration_mode = Some(crate::settings::AuxiliaryMode::Off);
        profile.draft = Some(crate::settings::DraftProfile {
            model_path: root.join("missing-draft.gguf").to_string_lossy().into(),
            ..Default::default()
        });
        assert_eq!(profile.required_files().collect::<Vec<_>>(), vec![profile.model_path.as_str()]);
        let preset = generate_preset(&settings).unwrap();
        assert!(!preset.contains("mmproj ="));
        assert!(!preset.contains("model-draft ="));
        assert!(preset.contains("spec-type = none"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn projectors_cannot_become_primary_or_speculative_draft_profiles() {
        let (root, _) = deletion_fixture();
        let path = root.join("renamed.gguf");
        std::fs::write(&path, tensor_header(2, Some("clip"))).unwrap();
        assert!(validate_profile_file(&path.to_string_lossy(), false)
            .unwrap_err()
            .contains("Auxiliary weights"));
        assert!(validate_profile_file(&path.to_string_lossy(), true)
            .unwrap_err()
            .contains("Projector"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn embedding_models_have_a_dedicated_chat_profile_error_without_quantization_failure() {
        let (root, _) = deletion_fixture();
        let path = root.join("encoder.gguf");
        std::fs::write(&path, tensor_header(2, Some("bert"))).unwrap();
        let metadata = gguf::read(&path).unwrap();
        assert!(metadata.compatibility_error.is_none());
        for draft in [false, true] {
            assert!(validate_profile_file(&path.to_string_lossy(), draft)
                .unwrap_err()
                .contains("Embedding and encoder"));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn split_models_preserve_uppercase_extensions_and_unicode_prefixes() {
        let (root, _) = deletion_fixture();
        let first = root.join("İMODEL-00001-OF-00002.GGUF");
        let second = root.join("İMODEL-00002-OF-00002.GGUF");
        let header = std::fs::read(root.join("model.gguf")).unwrap();
        std::fs::write(&first, &header).unwrap();
        std::fs::write(&second, &header).unwrap();
        assert_eq!(
            model_files(&first).unwrap(),
            vec![first.clone(), second.clone()]
        );
        assert_eq!(split_size(&first).unwrap(), (header.len() * 2) as u64);
        let scanned = scan(&Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Default::default()
        });
        let model = scanned.models.iter().find(|model| model.split).unwrap();
        assert!(model.error.is_none(), "{:?}", model.error);
        assert_eq!(model.name, "İMODEL-00001-OF-00002");
        {
            let _staged =
                StagedDeletion::prepare(model, model.size_bytes, &model.modified_at).unwrap();
        }
        assert!(first.exists() && second.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn deletion_fixture() -> (PathBuf, LocalModel) {
        let root = std::env::temp_dir().join(format!("h-studio-delete-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        std::fs::write(root.join("model.gguf"), header).unwrap();
        let settings = Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Settings::default()
        };
        let model = scan(&settings).models.remove(0);
        (root, model)
    }
    #[test]
    fn deletion_is_fingerprint_checked_and_rolls_back_until_committed() {
        let (root, model) = deletion_fixture();
        assert!(StagedDeletion::prepare(&model, model.size_bytes + 1, &model.modified_at).is_err());
        {
            let _staged =
                StagedDeletion::prepare(&model, model.size_bytes, &model.modified_at).unwrap();
            assert!(!Path::new(&model.path).exists());
        }
        assert!(Path::new(&model.path).exists());
        let staged = StagedDeletion::prepare(&model, model.size_bytes, &model.modified_at).unwrap();
        assert!(staged.finish().is_empty());
        assert!(!Path::new(&model.path).exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn split_deletion_restores_and_then_removes_the_complete_shard_set() {
        let (root, _) = deletion_fixture();
        let first = root.join("split-00001-of-00002.gguf");
        let second = root.join("split-00002-of-00002.gguf");
        std::fs::copy(root.join("model.gguf"), &first).unwrap();
        std::fs::copy(root.join("model.gguf"), &second).unwrap();
        let settings = Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Default::default()
        };
        let model = scan(&settings)
            .models
            .into_iter()
            .find(|m| m.split)
            .unwrap();
        {
            let _staged =
                StagedDeletion::prepare(&model, model.size_bytes, &model.modified_at).unwrap();
            assert!(!first.exists());
            assert!(!second.exists());
        }
        assert!(first.exists());
        assert!(second.exists());
        assert!(
            StagedDeletion::prepare(&model, model.size_bytes, &model.modified_at)
                .unwrap()
                .finish()
                .is_empty()
        );
        assert!(!first.exists());
        assert!(!second.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn model_marketplace_provenance_comes_only_from_matching_download_receipts() {
        let (root, model) = deletion_fixture();
        let settings = Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Default::default()
        };
        assert!(scan(&settings).models[0].marketplace_source_id.is_none());
        let path = Path::new(&model.path).with_extension("gguf.source.json");
        let sha = "b".repeat(64);
        std::fs::write(&path,serde_json::json!({"sizeBytes":model.size_bytes,"sha256":sha,"marketplaceSourceId":"team-models"}).to_string()).unwrap();
        let scanned = scan(&settings).models.remove(0);
        assert_eq!(
            scanned.marketplace_source_id.as_deref(),
            Some("team-models")
        );
        assert_eq!(scanned.download_sha256.as_deref(), Some(sha.as_str()));
        std::fs::write(&path,serde_json::json!({"sizeBytes":model.size_bytes+1,"sha256":sha,"marketplaceSourceId":"team-models"}).to_string()).unwrap();
        let scanned = scan(&settings).models.remove(0);
        assert!(scanned.marketplace_source_id.is_none());
        assert!(scanned.download_sha256.is_none());
        std::fs::write(
            &path,
            serde_json::json!({"sizeBytes":model.size_bytes,"sha256":sha,"source":"Hugging Face"})
                .to_string(),
        )
        .unwrap();
        assert_eq!(
            scan(&settings).models[0].marketplace_source_id.as_deref(),
            Some("huggingface")
        );
        std::fs::write(
            &path,
            serde_json::json!({"sizeBytes":model.size_bytes,"sha256":sha,"source":"Marketplace"})
                .to_string(),
        )
        .unwrap();
        assert!(
            scan(&settings).models[0].marketplace_source_id.is_none(),
            "unknown marketplace files must not be assigned an invented origin"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn catalog_presence_checks_receipts_external_files_and_actual_existence() {
        let (root, mut model) = deletion_fixture();
        let sha = "a".repeat(64);
        let directory = root.join("downloads");
        assert_eq!(
            local_download_match(
                &[model.clone()],
                &directory,
                "org/repo",
                "model.gguf",
                model.size_bytes,
                &sha
            )
            .unwrap()
            .1,
            "name-size"
        );
        std::fs::write(
            Path::new(&model.path).with_extension("gguf.source.json"),
            serde_json::to_vec(&serde_json::json!({"sizeBytes":model.size_bytes,"sha256":sha}))
                .unwrap(),
        )
        .unwrap();
        let scanned = scan(&Settings {
            model_directories: vec![root.to_string_lossy().into()],
            ..Default::default()
        });
        assert_eq!(scanned.models[0].download_sha256, Some(sha.clone()));
        model.download_sha256 = Some(sha.clone());
        assert_eq!(
            local_download_match(
                &[model.clone()],
                &directory,
                "other/repo",
                "renamed.gguf",
                model.size_bytes,
                &sha
            )
            .unwrap()
            .1,
            "receipt"
        );
        assert!(local_download_match(
            &[model.clone()],
            &directory,
            "org/repo",
            "model.gguf",
            model.size_bytes,
            &"b".repeat(64)
        )
        .is_none());
        std::fs::remove_file(&model.path).unwrap();
        assert!(local_download_match(
            &[model.clone()],
            &directory,
            "org/repo",
            "model.gguf",
            model.size_bytes,
            &sha
        )
        .is_none());
        std::fs::create_dir_all(directory.join("org--repo")).unwrap();
        std::fs::write(directory.join("org--repo/model.gguf"), b"wrong").unwrap();
        assert_eq!(
            local_download_match(
                &[],
                &directory,
                "org/repo",
                "model.gguf",
                model.size_bytes,
                &sha
            )
            .unwrap()
            .1,
            "destination-conflict"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn incomplete_split_models_cannot_be_exposed() {
        let root = std::env::temp_dir().join(format!("h-studio-split-{}", uuid::Uuid::new_v4()));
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
            model_profiles: vec![crate::settings::ModelProfile {
                id: "fixture".into(),
                api_alias: crate::library::model_id(&first),
                model_path: first.to_string_lossy().into_owned(),
                ..Default::default()
            }],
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
    fn inherited_context_is_clamped_and_explicit_model_limit_resolves_per_profile() {
        use crate::settings::ModelProfile;
        let root = std::env::temp_dir().join(format!(
            "h-studio-context-profiles-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut profiles = vec![];
        for (alias, context) in [
            ("small", Some(4096u32)),
            ("large", Some(262144u32)),
            ("unknown", None),
        ] {
            let path = root.join(format!("{alias}.gguf"));
            let mut header = b"GGUF".to_vec();
            header.extend(3u32.to_le_bytes());
            header.extend(0u64.to_le_bytes());
            header.extend(if context.is_some() { 2u64 } else { 0u64 }.to_le_bytes());
            if let Some(context) = context {
                let mut text = |value: &str| {
                    header.extend((value.len() as u64).to_le_bytes());
                    header.extend(value.as_bytes());
                };
                text("general.architecture");
                header.extend(8u32.to_le_bytes());
                header.extend(5u64.to_le_bytes());
                header.extend(b"llama");
                header.extend(20u64.to_le_bytes());
                header.extend(b"llama.context_length");
                header.extend(4u32.to_le_bytes());
                header.extend(context.to_le_bytes());
            }
            std::fs::write(&path, header).unwrap();
            profiles.push(ModelProfile {
                id: alias.into(),
                api_alias: alias.into(),
                model_path: path.to_string_lossy().to_string(),
                ..ModelProfile::default()
            });
        }
        let settings = Settings {
            context_size: 32768,
            model_profiles: profiles,
            ..Settings::default()
        };
        let preset = generate_preset(&settings).unwrap();
        assert!(preset
            .split("[small]")
            .nth(1)
            .unwrap()
            .starts_with(&format!(
                "\nmodel = {}\nreasoning = auto\nctx-size = 4096\n",
                settings.model_profiles[0].model_path
            )));
        assert!(preset
            .split("[large]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 32768\n"));
        assert!(preset
            .split("[unknown]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 32768\n"));
        let mut automatic = settings.clone();
        automatic.context_size = AUTO_CONTEXT;
        automatic.gpu_layers = "all".into();
        let fitted = generate_preset(&automatic).unwrap();
        for alias in ["small", "large", "unknown"] {
            let section = fitted.split(&format!("[{alias}]")).nth(1).unwrap().split("\n[").next().unwrap();
            assert!(section.contains("ctx-size = 0\nfit-ctx = 4096\nfit = on\n"));
            assert!(!section.contains("ctx-size = 1\n"));
        }
        automatic.model_profiles[1].context_size = Some(0);
        let fitted = generate_preset(&automatic).unwrap();
        let fixed = fitted.split("[large]").nth(1).unwrap().split("\n[").next().unwrap();
        assert!(fixed.contains("ctx-size = 262144\nfit-ctx = 2147483647\nfit = off\n"));
        let mut model_limit = settings.clone();
        model_limit.context_size = 0;
        let unlimited = generate_preset(&model_limit).unwrap();
        assert!(unlimited
            .split("[large]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 262144\n"));
        assert!(unlimited
            .split("[unknown]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 0\n"));
        let mut custom = settings.clone();
        custom.context_size = 16384;
        custom.model_profiles[1].context_size = Some(8192);
        custom.model_profiles[2].context_size = Some(0);
        let preset = generate_preset(&custom).unwrap();
        assert!(preset
            .split("[small]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 4096\n"));
        assert!(preset
            .split("[large]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 8192\n"));
        assert!(preset
            .split("[unknown]")
            .nth(1)
            .unwrap()
            .contains("ctx-size = 0\n"));
        assert_eq!(
            profile_context_size(&custom.model_profiles[2], 16384, None),
            None
        );
        assert_eq!(
            profile_context_size(&custom.model_profiles[2], 16384, Some(u64::MAX)),
            None
        );
        custom.model_profiles[0].context_size = Some(16384);
        assert_eq!(
            read_profile_context_size(&custom.model_profiles[0], 32768),
            Some(16384)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fitting_requires_an_automatic_allocation_dimension_and_never_overrides_explicit_off() {
        for (context, layers, expected) in [(AUTO_CONTEXT,"auto",true),(AUTO_CONTEXT,"all",true),(32768,"auto",true),(32768,"all",false),(0,"all",false),(0,"auto",true),(32768,"12",false)] {
            let settings = Settings { context_size: context, gpu_layers: layers.into(), ..Settings::default() };
            let mut profile = ModelProfile::default();
            assert_eq!(profile_memory_fit_enabled(&profile, &settings), expected);
            profile.fit = Some("on".into());
            assert_eq!(profile_memory_fit_enabled(&profile, &settings), expected);
            profile.fit = Some("off".into());
            assert!(!profile_memory_fit_enabled(&profile, &settings));
        }
        let settings = Settings::default();
        let profile = ModelProfile { context_size: Some(0), gpu_layers: Some("all".into()), ..Default::default() };
        assert!(!profile_context_is_auto(&profile, settings.context_size));
        assert!(!profile_memory_fit_enabled(&profile, &settings));
        assert_eq!(profile_context_size(&ModelProfile::default(), AUTO_CONTEXT, Some(262144)), None);
        assert_eq!(profile_context_size(&profile, AUTO_CONTEXT, Some(262144)), Some(262144));
        assert_eq!(profile_context_size(&ModelProfile { context_size: Some(AUTO_CONTEXT), ..Default::default() }, 32768, Some(262144)), None);
    }

    #[test]
    fn zero_layers_auto_context_fits_cpu_without_moving_the_draft_or_saved_selection() {
        let root=std::env::temp_dir().join(format!("hstudio-cpu-fit-draft-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let main=root.join("main.gguf");let draft=root.join("draft.gguf");
        let mut header=b"GGUF".to_vec();header.extend(3u32.to_le_bytes());header.extend(0u64.to_le_bytes());header.extend(0u64.to_le_bytes());
        std::fs::write(&main,&header).unwrap();std::fs::write(&draft,&header).unwrap();
        let mut settings=Settings {model_profiles:vec![ModelProfile {id:"cpu".into(),api_alias:"cpu".into(),model_path:main.to_string_lossy().into(),gpu_layers:Some("0".into()),draft:Some(crate::settings::DraftProfile {model_path:draft.to_string_lossy().into(),..Default::default()}),..Default::default()}],..Default::default()};
        let saved=settings.clone();
        let automatic=generate_preset_with_auto_device(&settings,Some("MTL0")).unwrap();
        let cpu=automatic.split("[cpu]\n").nth(1).unwrap();
        assert!(cpu.contains("device = none\n"));assert!(cpu.contains("spec-draft-device = MTL0\n"));assert_eq!(settings,saved);
        settings.device="Vulkan0".into();
        let inherited=generate_preset(&settings).unwrap();
        assert!(inherited.contains("spec-draft-device = Vulkan0\n"));
        settings.model_profiles[0].draft.as_mut().unwrap().device=Some("CUDA0".into());
        let explicit=generate_preset(&settings).unwrap();
        assert!(explicit.contains("spec-draft-device = CUDA0\n"));assert_eq!(settings.device,"Vulkan0");
        settings.model_profiles[0].context_size=Some(4096);
        let fixed=generate_preset(&settings).unwrap();
        assert!(!fixed.split("[cpu]\n").nth(1).unwrap().lines().any(|line|line=="device = none"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profiles_preserve_api_aliases_and_pair_draft_inside_one_section() {
        use crate::settings::{DraftProfile, ModelProfile};
        let root = std::env::temp_dir().join(format!("h-studio-profiles-{}", uuid::Uuid::new_v4()));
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
        assert!(ini.contains("batch-size = 512\nubatch-size = 256\ncache-type-k = f16\ncache-type-v = f16\nfit = on\nfit-target = 1024\nflash-attn = auto"));
        assert!(ini.contains("sleep-idle-seconds = 60"));
        let mut more_gpu_headroom = settings.clone();
        more_gpu_headroom.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
        more_gpu_headroom.vram_reserve_mib = 2048;
        assert!(generate_preset(&more_gpu_headroom)
            .unwrap()
            .contains("fit-target = 2048\n"));
        more_gpu_headroom.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
        assert!(generate_preset(&more_gpu_headroom)
            .unwrap()
            .contains("fit-target = 1024\n"));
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
