use crate::{
    downloads::images::InstalledImageModel, gpu_memory, image_generation as engine, model_api,
    provider_control, runner, settings::Settings, CoreState,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
};
use tokio::sync::watch;

// Colons are invalid in API aliases. The prefix identifies the model kind in
// saved chat selections without becoming part of the public API model ID.
pub(crate) const ALIAS_PREFIX: &str = "image-profile:";
const LEGACY_ALIAS_PREFIX: &str = "image:";
const MIB: u64 = 1024 * 1024;

pub(crate) fn is_chat_selection(selection: &str) -> bool {
    selection.starts_with(ALIAS_PREFIX) || selection.starts_with(LEGACY_ALIAS_PREFIX)
}

pub(crate) fn enabled_profile<'a>(settings: &'a Settings, alias: &str) -> Option<&'a crate::settings::ImageProfile> {
    settings.image_profiles.iter().find(|profile| profile.enabled && profile.api_alias == alias)
}

pub(crate) fn chat_profile<'a>(
    settings: &'a Settings,
    selection: &str,
) -> Result<&'a crate::settings::ImageProfile, String> {
    if let Some(alias) = selection.strip_prefix(ALIAS_PREFIX) {
        return enabled_profile(settings, alias)
            .ok_or_else(|| "Enable this image API profile in API access before generating.".into());
    }
    // A legacy conversation can keep its selection only if it maps to a
    // single enabled profile. Never expose an installed package implicitly.
    let model_id = selection.strip_prefix(LEGACY_ALIAS_PREFIX).ok_or("Select an image API profile.")?;
    let mut candidates = settings.image_profiles.iter().filter(|profile| {
        profile.enabled && profile.image_model_id == model_id
    });
    match (candidates.next(), candidates.next()) {
        (Some(profile), None) => Ok(profile),
        (None, _) => Err("Create and enable an API profile for this image model in API access.".into()),
        _ => Err("Choose which image API profile to use in the model selector.".into()),
    }
}

/// The inference gateway only retains a weak runner reference. A strong
/// reference would keep its own listener alive after the provider stops.
#[derive(Clone)]
pub(crate) struct ImageExecutor {
    data_dir: PathBuf,
    resources: PathBuf,
    settings: Arc<Mutex<Settings>>,
    runner: Weak<Mutex<runner::Runner>>,
    operation_gate: Arc<Mutex<()>>,
    image_active: Arc<AtomicBool>,
    #[cfg(test)]
    manifest_test_hash: Option<String>,
}

impl ImageExecutor {
    pub(crate) fn from_core(core: &CoreState) -> Self {
        Self {
            data_dir: core.data_dir.clone(),
            resources: core.resources.clone(),
            settings: core.settings.clone(),
            runner: Arc::downgrade(&core.runner),
            operation_gate: core.operation_gate.clone(),
            image_active: core.image_active.clone(),
            #[cfg(test)]
            manifest_test_hash: core.image_runtime_test_hash.clone(),
        }
    }

    pub(crate) fn settings(&self) -> Result<Settings, String> {
        self.settings.lock().map(|settings| settings.clone())
            .map_err(|_| "Settings state unavailable".into())
    }

    fn backends(&self) -> Vec<engine::ImageBackend> {
        #[cfg(test)]
        if let Some(hash) = &self.manifest_test_hash {
            return engine::available_backends_bound(&self.resources, hash);
        }
        engine::available_backends(&self.resources)
    }

    pub(crate) fn runtime_available(&self) -> bool {
        !self.backends().is_empty()
    }

    fn log(&self, level: &str, message: String) {
        if let Some(runner) = self.runner.upgrade() {
            if let Ok(runner) = runner.lock() {
                runner.push(level, message);
            }
        }
    }
}

pub(crate) fn lock_model_files(core: &CoreState, exclusive: bool) -> Result<std::fs::File, String> {
    lock_model_files_at(&core.data_dir, exclusive)
}

fn lock_model_files_at(data_dir: &Path, exclusive: bool) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_dir.join("image-model-files.lock"))
        .map_err(|_| "Image model storage is unavailable.")?;
    let lock = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    lock.map_err(|_| "Wait for the image model operation to finish.")?;
    Ok(file)
}

struct ImageJob(Arc<AtomicBool>);
impl Drop for ImageJob {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Admission {
    _files: std::fs::File,
    _job: ImageJob,
    _provider: Option<model_api::ImageAdmission>,
    backend: Option<String>,
}

fn admit(
    core: &ImageExecutor,
    profile_alias: &str,
    model_id: &str,
    require_provider: bool,
) -> Result<(Settings, Admission), String> {
    let _operation = core
        .operation_gate
        .lock()
        .map_err(|_| "Provider operation unavailable")?;
    let settings = core.settings()?;
    if !enabled_profile(&settings, profile_alias).is_some_and(|profile| profile.image_model_id == model_id) {
        return Err("The image API profile was disabled or changed. Choose it again.".into());
    }
    let files = lock_model_files_at(&core.data_dir, false)?;
    if core.image_active.swap(true, Ordering::AcqRel) {
        return Err("An image is already being generated on this computer.".into());
    }
    let job = ImageJob(core.image_active.clone());
    let runner = core.runner.upgrade().ok_or("Provider state unavailable")?;
    let mut runner = runner.lock()
        .map_err(|_| "Provider state unavailable")?;
    let (provider, backend) = if runner.running() {
        let (api, backend) = runner.model_control()?;
        (Some(api.admit_image()?), Some(backend))
    } else if require_provider {
        return Err("The hStudio provider is stopped.".into());
    } else {
        (None, None)
    };
    Ok((settings, Admission {
        _files: files,
        _provider: provider,
        _job: job,
        backend,
    }))
}

fn weights_bytes(model: &engine::ImageModel) -> Result<u64, String> {
    [&model.weights]
        .into_iter()
        .chain(
            [
                &model.text_encoder,
                &model.clip_l,
                &model.clip_g,
                &model.t5xxl,
                &model.vae,
            ]
            .into_iter()
            .filter_map(Option::as_ref),
        )
        .try_fold(0u64, |total, path| {
            let bytes = std::fs::metadata(path)
                .map_err(|_| "A required image model file is missing.")?
                .len();
            total
                .checked_add(bytes)
                .ok_or_else(|| "Image model size exceeds the supported range.".into())
        })
}

// ComfyUI marks packed linear weights with a matching .comfy_quant tensor.
// Inspect just the bounded Safetensors header, since installed filenames are
// normalized and cannot tell us whether the encoder uses packed INT8 kernels.
fn has_packed_encoder(path: &Path) -> Option<u64> {
    let mut file = engine::regular_file(path, u64::MAX).ok()?;
    let size = file.metadata().ok()?.len();
    let mut prefix = [0; 8];
    file.read_exact(&mut prefix).ok()?;
    let length = u64::from_le_bytes(prefix);
    if length == 0 || length > (4 * MIB).min(size.saturating_sub(8)) {
        return None;
    }
    let mut header = vec![0; length as usize];
    file.read_exact(&mut header).ok()?;
    packed_encoder_header(&header).then_some(size)
}

fn packed_encoder_header(header: &[u8]) -> bool {
    let Ok(tensors) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(header)
    else {
        return false;
    };
    tensors.iter().any(|(name, tensor)| {
        tensor["dtype"] == "I8"
            && name.strip_suffix(".weight").is_some_and(|module| {
                tensors.contains_key(&format!("{module}.comfy_quant"))
            })
    })
}

type BackendPlan = (engine::ImageBackend, Option<engine::VulkanPlacement>);

fn vulkan_placement(
    weights: u64,
    cpu_encoder_weights: u64,
    buffer_allowance: u64,
    ram_budget: u64,
    vram_budget: u64,
) -> Option<engine::VulkanPlacement> {
    let cpu_workspace = if cpu_encoder_weights > 0 {
        buffer_allowance
    } else {
        1024 * MIB
    };
    let host_need = weights.saturating_add(cpu_workspace);
    let gpu_need = weights
        .saturating_sub(cpu_encoder_weights)
        .saturating_add(buffer_allowance);
    // The engine's native fitter measures the loaded tensors. The stored
    // weights plus workspace are our admission estimate, not a second copy
    // of every tensor in VRAM.
    (host_need <= ram_budget && gpu_need <= vram_budget).then_some(engine::VulkanPlacement {
        budget_mib: vram_budget / MIB,
        text_encoder_cpu: cpu_encoder_weights > 0,
    })
}

fn choose_backend(
    settings: &Settings,
    backends: &[engine::ImageBackend],
    weights: u64,
    complete_checkpoint: bool,
    pixels: (u64, u64),
    cpu_encoder_weights: u64,
    use_available_memory: bool,
) -> Option<BackendPlan> {
    use engine::ImageBackend::{Cpu, Metal, Vulkan};
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let ram_available = if use_available_memory {
        runner::system_available_memory(&system)
    } else {
        system.total_memory()
    };
    let ram_budget = runner::admission_ram_budget(settings)
        .map(|budget| {
            let limit = budget.process_limit_mib;
            (if use_available_memory {
                limit.min(budget.available_after_reserve_mib)
            } else {
                limit
            }) * MIB
        })
        .unwrap_or(ram_available)
        .min(ram_available);
    let base_allowance = if complete_checkpoint { 1536 * MIB } else { 2048 * MIB };
    let (requested, reference) = pixels;
    let buffer_allowance = base_allowance.saturating_mul(requested.max(reference)).div_ceil(reference.max(1));
    let working_set = if complete_checkpoint {
        weights
    } else {
        weights.saturating_mul(2)
    }
    .saturating_add(buffer_allowance);
    if settings.device != "none" && backends.contains(&Metal) && working_set <= ram_budget {
        return Some((Metal, None));
    }
    if settings.device != "none" && backends.contains(&Vulkan) {
        let devices = gpu_memory::sample();
        // A native ordinal alone cannot identify the adapter being measured.
        // Accelerate automatically only when the host reports one GPU.
        if let [device] = devices.as_slice() {
            if device.memory_kind == gpu_memory::MemoryKind::Dedicated {
                if let Some(total) = device.total_bytes {
                    let free = device.available_bytes.or_else(|| {
                        device.used_bytes.map(|used| total.saturating_sub(used))
                    });
                    let (reserve, limit) =
                        runner::fit_vram_budget(settings, total).unwrap_or((0, total));
                    let usable = if use_available_memory { free } else { Some(total) };
                    if let Some(placement) = usable.and_then(|available| {
                        vulkan_placement(
                            weights,
                            cpu_encoder_weights,
                            buffer_allowance,
                            ram_budget,
                            available.min(total).saturating_sub(reserve).min(limit),
                        )
                    }) {
                        return Some((Vulkan, Some(placement)));
                    }
                }
            }
        }
    }
    (backends.contains(&Cpu) && working_set <= ram_budget).then_some((Cpu, None))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageSize {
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

pub(crate) async fn generate(
    core: &ImageExecutor,
    profile_alias: &str,
    require_provider: bool,
    model: InstalledImageModel,
    prompt: String,
    input: Option<PathBuf>,
    size: Option<ImageSize>,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
) -> Result<Vec<u8>, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    if input.is_some() && !model.supports_edit {
        return Err("This model generates images from text. Choose a model with image editing to use an attachment.".into());
    }
    let size = size.unwrap_or(ImageSize { width: model.width, height: model.height });
    size.validate()?;
    let reference_pixels = u64::from(model.width) * u64::from(model.height);
    let requested_pixels = u64::from(size.width) * u64::from(size.height);
    let resources = core.resources.clone();
    let model_files = engine::ImageModel {
        weights: model.weights,
        text_encoder: model.text_encoder,
        clip_l: model.clip_l,
        clip_g: model.clip_g,
        t5xxl: model.t5xxl,
        vae: model.vae,
        complete_checkpoint: model.complete_checkpoint,
        sigma_preset: model.sigma_preset,
    };
    let owner = core.clone();
    let alias = profile_alias.to_owned();
    let model_id = model.id;
    // Provider API threads shut down with their listener. Use the host pool
    // so stopping the provider while admission waits cannot deadlock it.
    let (settings, admission) = tauri::async_runtime::spawn_blocking(move || {
        admit(&owner, &alias, &model_id, require_provider)
    }).await.map_err(|_| "Image admission stopped.")??;
    let mut backends = core.backends();
    if backends.is_empty() {
        return Err(
            "The image generation runtime is unavailable. Reinstall or update hStudio.".into(),
        );
    }
    let weights = weights_bytes(&model_files)?;
    if weights != model.size_bytes {
        return Err("An image model file has changed. Download the model again.".into());
    }
    let mut cpu_encoder_weights = 0;
    if settings.device != "none" && backends.contains(&engine::ImageBackend::Vulkan) {
        let capabilities = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            available = engine::probe_vulkan(&resources) => available,
        };
        match capabilities {
            None => backends.retain(|backend| *backend != engine::ImageBackend::Vulkan),
            Some(false) => {
                // This runtime can fail when the Vulkan scheduler splits
                // packed encoder operations across devices without INT8 dot.
                // Keep the diffusion and VAE graphs on Vulkan.
                if let Some(encoder) = model_files.text_encoder.clone() {
                    cpu_encoder_weights =
                        tokio::task::spawn_blocking(move || has_packed_encoder(&encoder))
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or(0);
                }
            }
            Some(true) => {}
        }
    }
    let mut backend = choose_backend(
        &settings,
        &backends,
        weights,
        model.complete_checkpoint,
        (requested_pixels, reference_pixels),
        cpu_encoder_weights,
        true,
    );
    if let Some(endpoint) = admission.backend.as_deref() {
        if backend.is_none_or(|(device, _)| device == engine::ImageBackend::Cpu) {
            let desired = choose_backend(
                &settings,
                &backends,
                weights,
                model.complete_checkpoint,
                (requested_pixels, reference_pixels),
                cpu_encoder_weights,
                false,
            );
            if let Some((desired_device, _)) =
                desired.filter(|(device, _)| backend.is_none() || *device != engine::ImageBackend::Cpu)
            {
                while !*cancel.borrow() {
                    match provider_control::release_for_image(endpoint).await {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(error) if backend.is_some() => {
                            core.log(
                                "warning",
                                format!("Could not release an idle model for image generation: {error}"),
                            );
                            break;
                        }
                        Err(error) => return Err(error),
                    }
                    if let Some(plan) = choose_backend(
                        &settings,
                        &backends,
                        weights,
                        model.complete_checkpoint,
                        (requested_pixels, reference_pixels),
                        cpu_encoder_weights,
                        true,
                    ) {
                        backend = Some(plan);
                        if plan.0 == desired_device {
                            break;
                        }
                    }
                }
            }
        }
    }
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let (backend, vulkan) = backend.ok_or("Not enough memory is available for this image model. Close other applications, choose a smaller model, or review Memory protection in Settings.")?;
    core.log(
        "info",
        format!(
            "Generating an image with {} using {:?}{}",
            model.name, backend,
            if vulkan.is_some_and(|placement| placement.text_encoder_cpu) {
                " (text encoder on CPU)"
            } else {
                ""
            }
        ),
    );
    let request = engine::ImageRequest {
        prompt,
        width: size.width,
        height: size.height,
        steps: model.steps,
        seed: None,
        guidance: Some(model.guidance),
        input_image: input,
        vulkan,
    };
    #[cfg(test)]
    if let Some(hash) = &core.manifest_test_hash {
        return engine::generate_bound(&resources, hash, &model_files, &request, backend, cancel, progress).await;
    }
    engine::generate(
        &resources,
        &model_files,
        &request,
        backend,
        cancel,
        progress,
    )
    .await
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_selections_never_implicitly_expose_a_model() {
        let mut settings = Settings::default();
        let id = "a".repeat(64);
        let legacy = format!("image:{id}");
        let selection = format!("{ALIAS_PREFIX}first");
        assert!(chat_profile(&settings, &selection).is_err());
        assert!(chat_profile(&settings, &legacy).is_err());

        settings.image_profiles.push(crate::settings::ImageProfile {
            id: "first".into(), api_alias: "first".into(), name: "First".into(),
            image_model_id: id, enabled: true,
        });
        assert_eq!(chat_profile(&settings, &selection).unwrap().api_alias, "first");
        assert_eq!(chat_profile(&settings, &legacy).unwrap().api_alias, "first");

        let mut second = settings.image_profiles[0].clone();
        second.id = "second".into();
        second.api_alias = "second".into();
        settings.image_profiles.push(second);
        assert!(chat_profile(&settings, &legacy).is_err());
        assert_eq!(chat_profile(&settings, &selection).unwrap().api_alias, "first");

        settings.image_profiles[0].enabled = false;
        assert!(chat_profile(&settings, &selection).is_err());
        assert_eq!(chat_profile(&settings, &legacy).unwrap().api_alias, "second");
    }

    #[test]
    fn detects_packed_safetensors_encoder_without_using_its_name() {
        assert!(packed_encoder_header(br#"{"layer.weight":{"dtype":"I8"},"layer.comfy_quant":{}}"#));
        assert!(!packed_encoder_header(br#"{"layer.weight":{"dtype":"I8"},"other.comfy_quant":{}}"#));
        assert!(!packed_encoder_header(br#"{"layer.weight":{"dtype":"F16"},"layer.comfy_quant":{}}"#));
    }

    #[test]
    fn vulkan_admits_the_measured_package_without_doubling_weights() {
        let gib = 1024 * MIB;
        let weights = 17_283_091_112;
        let allowed = vulkan_placement(weights, 0, 2 * gib, 52 * gib, 21 * gib).unwrap();
        assert_eq!(allowed.budget_mib, 21 * 1024);
        assert!(!allowed.text_encoder_cpu);
        assert!(vulkan_placement(weights, 0, 2 * gib, 52 * gib, 15 * gib).is_none());
        let hybrid = vulkan_placement(weights, 9_350_798_360, 2 * gib, 52 * gib, 15 * gib).unwrap();
        assert!(hybrid.text_encoder_cpu);
        assert!(vulkan_placement(weights, 9_350_798_360, 2 * gib, 16 * gib, 15 * gib).is_none());
    }
}
