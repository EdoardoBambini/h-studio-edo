use crate::{
    downloads::images::InstalledImageModel, gpu_memory, image_generation as engine, model_api,
    provider_control, runner, settings::Settings, CoreState,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, Weak,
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
        return settings.image_profiles.iter().find(|profile| profile.api_alias == alias)
            .ok_or_else(|| "The selected image model configuration is unavailable.".into());
    }
    // A legacy conversation can keep its selection only if it maps to a
    // single enabled profile. Never expose an installed package implicitly.
    let model_id = selection.strip_prefix(LEGACY_ALIAS_PREFIX).ok_or("Select an image model.")?;
    let mut candidates = settings.image_profiles.iter().filter(|profile| {
        profile.image_model_id == model_id
    });
    match (candidates.next(), candidates.next()) {
        (Some(profile), None) => Ok(profile),
        (None, _) => Err("The selected image model configuration is unavailable. Choose another model.".into()),
        _ => Err("Choose a configuration for this image model in the model selector.".into()),
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImageJobInfo {
    pub profile_alias: String,
    pub model_name: String,
    pub width: u32,
    pub height: u32,
}

pub(crate) struct ImageJobs {
    cancellation: watch::Sender<u64>,
    current: Mutex<Option<ImageJobInfo>>,
    idle: Condvar,
}

impl Default for ImageJobs {
    fn default() -> Self {
        Self { cancellation: watch::channel(0).0, current: Mutex::new(None), idle: Condvar::new() }
    }
}

impl ImageJobs {
    pub(crate) fn snapshot(&self) -> Option<ImageJobInfo> {
        self.current.lock().ok().and_then(|job| job.clone())
    }

    pub(crate) fn cancel(&self) {
        self.cancellation.send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    }

    pub(crate) fn wait_idle(&self) -> Result<(), String> {
        let current = self.current.lock().map_err(|_| "Image job state unavailable")?;
        let (current, _) = self.idle.wait_timeout_while(current, std::time::Duration::from_secs(10), |job| job.is_some())
            .map_err(|_| "Image job state unavailable")?;
        if current.is_some() { Err("The image engine is still stopping. Wait before starting the provider again.".into()) }
        else { Ok(()) }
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
    jobs: Arc<ImageJobs>,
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
            jobs: core.image_jobs.clone(),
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

    async fn wait_provider_stopped(&self) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let owner = self.clone();
            let stopped = tauri::async_runtime::spawn_blocking(move || {
                // Configuration temporarily moves the Runner outside its mutex.
                // Only inspect a stable owner, without blocking a concurrent Stop.
                let Ok(_operation) = owner.operation_gate.try_lock() else { return false; };
                let Some(runner) = owner.runner.upgrade() else { return true; };
                let Ok(mut runner) = runner.try_lock() else { return false; };
                !runner.running()
            }).await;
            if stopped.unwrap_or(true) {
                self.jobs.cancel();
                return;
            }
        }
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

struct ImageJob(Arc<AtomicBool>, Arc<ImageJobs>);
impl Drop for ImageJob {
    fn drop(&mut self) {
        // Publish idle under the condition variable's mutex so Stop cannot
        // miss cleanup and return while the old job still owns admission.
        let mut current = self.1.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.0.store(false, Ordering::Release);
        *current = None;
        self.1.idle.notify_all();
    }
}

struct Admission {
    _files: std::fs::File,
    _provider: Option<model_api::ImageAdmission>,
    backend: Option<String>,
    cancellation: watch::Receiver<u64>,
    // Notify Stop only after file and API admission guards have been released.
    _job: ImageJob,
}

fn admit(
    core: &ImageExecutor,
    profile_alias: &str,
    model_id: &str,
    job_info: ImageJobInfo,
    require_exposed: bool,
    expected_profile_id: Option<&str>,
) -> Result<(Settings, Admission), String> {
    let _operation = core
        .operation_gate
        .lock()
        .map_err(|_| "Provider operation unavailable")?;
    let settings = core.settings()?;
    if !settings.image_profiles.iter().any(|profile| profile.api_alias == profile_alias && profile.image_model_id == model_id && (!require_exposed || profile.enabled) && expected_profile_id.is_none_or(|id| profile.id == id)) {
        return Err("The image model configuration changed or its API access was disabled. Choose it again.".into());
    }
    let files = lock_model_files_at(&core.data_dir, false)?;
    if core.image_active.swap(true, Ordering::AcqRel) {
        return Err("An image is already being generated on this computer.".into());
    }
    let job = ImageJob(core.image_active.clone(), core.jobs.clone());
    let runner = core.runner.upgrade().ok_or("Provider state unavailable")?;
    let mut runner = runner.lock()
        .map_err(|_| "Provider state unavailable")?;
    let (provider, backend) = if runner.running() {
        let (api, backend) = runner.model_control()?;
        (Some(api.admit_image()?), Some(backend))
    } else {
        return Err("Start the provider before generating an image.".into());
    };
    let cancellation = core.jobs.cancellation.subscribe();
    *core.jobs.current.lock().map_err(|_| "Image job state unavailable")? = Some(job_info);
    Ok((settings, Admission {
        _files: files,
        _provider: provider,
        _job: job,
        backend,
        cancellation,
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

/// Text and image runtimes have independent device ordinals. Reuse a stored
/// physical choice only when it identifies the one adapter exposed by both.
fn selected_image_gpu(settings: &Settings, samples: &[gpu_memory::GpuMemorySnapshot]) -> Result<bool, String> {
    if settings.device == "none" { return Ok(false); }
    if settings.device.is_empty() { return Ok(true); }
    let [sample] = samples else {
        return Err("The selected device cannot be mapped to a single image GPU. Choose Auto or CPU in Provider defaults.".into());
    };
    let unavailable = || "The selected GPU is unavailable to the image engine. Choose Auto or CPU in Provider defaults.".to_string();
    if !settings.device_identities.is_empty() {
        if settings.device_identities.len() != 1 { return Err(unavailable()); }
        let identity = &settings.device_identities[0];
        let matches = if let Some((_, pci)) = identity.split_once(":pci:") {
            gpu_memory::matches_pci(&sample.id, pci)
        } else if let Some(name) = identity.strip_prefix("metal:built-in:") {
            sample.memory_kind == gpu_memory::MemoryKind::Unified && sample.name == name
        } else { false };
        return matches.then_some(true).ok_or_else(unavailable);
    }
    // The native image probe separately confirms exactly one GPU. With no
    // saved physical identity, only ordinal zero can refer to that adapter.
    let device = settings.device.to_ascii_lowercase();
    let supported = ["vulkan0", "cuda0", "hip0", "rocm0", "sycl0", "mtl0", "metal0"];
    supported.contains(&device.as_str()).then_some(true).ok_or_else(unavailable)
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
    gpu_enabled: bool,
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
    if gpu_enabled && backends.contains(&Metal) && working_set <= ram_budget {
        return Some((Metal, None));
    }
    if gpu_enabled && backends.contains(&Vulkan) {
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

pub(crate) type ImageSize = crate::settings::ImageSize;

pub(crate) fn resolve_image_size(settings: &Settings, profile_alias: &str, model: &InstalledImageModel,
    requested: Option<ImageSize>, expected_profile_id: Option<&str>,
) -> Result<ImageSize, String> {
    let profile = settings.image_profiles.iter().find(|profile| profile.api_alias == profile_alias
        && profile.image_model_id == model.id && expected_profile_id.is_none_or(|id| profile.id == id))
        .ok_or("The image model configuration changed or its API access was disabled. Choose it again.")?;
    let size = requested.or(profile.image_size).unwrap_or(ImageSize {width:model.width,height:model.height});
    size.validate()?;
    Ok(size)
}

pub(crate) async fn generate(
    core: &ImageExecutor,
    profile_alias: &str,
    model: InstalledImageModel,
    prompt: String,
    input: Option<PathBuf>,
    size: Option<ImageSize>,
    require_exposed: bool,
    expected_profile_id: Option<String>,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
) -> Result<Vec<u8>, String> {
    generate_with_stages(core, profile_alias, model, prompt, input, size, require_exposed,
        expected_profile_id, cancel, progress, |_| {}).await
}

pub(crate) async fn generate_with_stages(
    core: &ImageExecutor, profile_alias: &str, model: InstalledImageModel,
    prompt: String, input: Option<PathBuf>, size: Option<ImageSize>, require_exposed: bool,
    expected_profile_id: Option<String>, cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
    mut stage: impl FnMut(engine::ImageStageProgress) + Send,
) -> Result<Vec<u8>, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    if input.is_some() && !model.supports_edit {
        return Err("This model generates images from text. Choose a model with image editing to use an attachment.".into());
    }
    let size = resolve_image_size(&core.settings()?, profile_alias, &model, size, expected_profile_id.as_deref())?;
    let started = std::time::Instant::now();
    core.log("info", format!("Preparing image generation: {} × {}, {} sampling steps", size.width, size.height, model.steps));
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
    let info = ImageJobInfo { profile_alias: alias.clone(), model_name: model.name.clone(), width: size.width, height: size.height };
    let model_id = model.id;
    // Provider API threads shut down with their listener. Use the host pool
    // so stopping the provider while admission waits cannot deadlock it.
    let (settings, admission) = tauri::async_runtime::spawn_blocking(move || {
        admit(&owner, &alias, &model_id, info, require_exposed, expected_profile_id.as_deref())
    }).await.map_err(|_| "Image admission stopped.")??;
    let mut provider_cancel = admission.cancellation.clone();
    let (cancel_job, mut job_cancel) = watch::channel(false);
    let generation = async {
        let cancel = &mut job_cancel;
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
        let samples = gpu_memory::sample();
        let gpu_enabled = selected_image_gpu(&settings, &samples)?;
        let mut cpu_encoder_weights = 0;
        if gpu_enabled && backends.contains(&engine::ImageBackend::Vulkan) {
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
            gpu_enabled,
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
                    gpu_enabled,
                    (requested_pixels, reference_pixels),
                    cpu_encoder_weights,
                    false,
                );
                if let Some((desired_device, _)) =
                    desired.filter(|(device, _)| backend.is_none() || *device != engine::ImageBackend::Cpu)
                {
                    while !*cancel.borrow() {
                        let released = provider_control::release_for_image(endpoint).await;
                        // Keep admission until an in-flight unload settles,
                        // then treat an interrupted Stop as cancellation rather
                        // than reporting an expected engine shutdown as a fault.
                        if *cancel.borrow() { return Err("Cancelled".into()); }
                        match released {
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
                            gpu_enabled,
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
        if gpu_enabled && backend == engine::ImageBackend::Cpu && !settings.device.is_empty() {
            return Err("The selected GPU is unavailable or does not have enough memory for this image model. Choose Auto or CPU in Provider defaults, reduce the resolution, or use a smaller image model.".into());
        }
        core.log(
            "info",
            format!(
                "Generating {} × {} image with {} using {:?}{}",
                size.width, size.height, model.name, backend,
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
            vulkan_memory_workaround: settings.vulkan_memory_workaround,
        };
        let mut last_stage = None;
        let phases = |next: engine::ImageStageProgress| {
            if last_stage != Some(next.stage) {
                core.log("info", format!("Image generation {} × {}: {} after {:.1}s", size.width, size.height, next.stage.label(), started.elapsed().as_secs_f32()));
                last_stage = Some(next.stage);
            }
            stage(next);
        };
        #[cfg(test)]
        if let Some(hash) = &core.manifest_test_hash {
            return engine::generate_bound_with_stages(&resources, hash, &model_files, &request, backend, cancel, progress, phases).await;
        }
        engine::generate_with_stages(
            &resources,
            &model_files,
            &request,
            backend,
            cancel,
            progress,
            phases,
        )
        .await
    };
    tokio::pin!(generation);
    let result = tokio::select! {
        biased;
        _ = async { let _ = cancel.wait_for(|cancelled| *cancelled).await; } => {
            cancel_job.send_replace(true);
            generation.await
        }
        _ = provider_cancel.changed() => {
            cancel_job.send_replace(true);
            generation.await
        }
        _ = core.wait_provider_stopped() => {
            cancel_job.send_replace(true);
            generation.await
        }
        result = &mut generation => result,
    };
    let status = if result.is_ok() { "completed" } else if result.as_ref().err().is_some_and(|error| error == "Cancelled") { "cancelled" } else { "failed" };
    core.log(if status == "failed" {"error"} else {"info"}, format!("Image generation {} × {} {status} after {:.1}s", size.width, size.height, started.elapsed().as_secs_f32()));
    result

}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_request_size_overrides_saved_default_and_keeps_native_inheritance() {
        let mut settings = Settings::default();
        let native = InstalledImageModel { id: "fixture-image".into(), name: "Fixture".into(),
            weights: PathBuf::new(), vae: None, clip_l: None, clip_g: None, t5xxl: None,
            text_encoder: None, complete_checkpoint: true, width: 1024, height: 1024,
            steps: 2, guidance: 1.0, sigma_preset: None, supports_edit: true, size_bytes: 1 };
        settings.image_profiles.push(crate::settings::ImageProfile { id: "fixture-profile".into(),
            api_alias: "fixture-alias".into(), name: "Fixture".into(), image_model_id: native.id.clone(),
            enabled: false, is_default: false, image_size: Some(ImageSize { width: 512, height: 384 }) });
        assert_eq!(resolve_image_size(&settings, "fixture-alias", &native, None, Some("fixture-profile")).unwrap(), ImageSize { width: 512, height: 384 });
        assert_eq!(resolve_image_size(&settings, "fixture-alias", &native, Some(ImageSize { width: 256, height: 512 }), Some("fixture-profile")).unwrap(), ImageSize { width: 256, height: 512 });
        settings.image_profiles[0].image_size = None;
        assert_eq!(resolve_image_size(&settings, "fixture-alias", &native, None, None).unwrap(), ImageSize { width: 1024, height: 1024 });
        assert!(resolve_image_size(&settings, "fixture-alias", &native, Some(ImageSize { width: 257, height: 512 }), None).is_err());
        assert!(resolve_image_size(&settings, "fixture-alias", &native, None, Some("replaced-profile")).is_err());
    }

    #[test]
    fn image_selections_never_implicitly_expose_a_model() {
        let mut settings = Settings::default();
        let id = "a".repeat(64);
        let legacy = format!("image:{id}");
        let selection = format!("{ALIAS_PREFIX}first");
        assert!(chat_profile(&settings, &selection).is_err());
        assert!(chat_profile(&settings, &legacy).is_err());

        settings.image_profiles.push(crate::settings::ImageProfile {
            image_size: None, id: "first".into(), api_alias: "first".into(), name: "First".into(),
            image_model_id: id, enabled: true, is_default: false,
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
        assert_eq!(chat_profile(&settings, &selection).unwrap().api_alias, "first");
        assert!(enabled_profile(&settings, "first").is_none());
        assert!(chat_profile(&settings, &legacy).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelled_stale_and_failed_tool_preparation_release_image_admission() {
        let root = std::env::temp_dir().join(format!("hstudio-image-tool-admission-{}", uuid::Uuid::new_v4()));
        let core = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let fixture = root.join("fixture.safetensors");
        std::fs::write(&fixture, "fake weights").unwrap();
        let folder = root.join("models");
        let id = crate::downloads::images::test_image_install(&folder, &fixture).await;
        let mut settings = core.settings_snapshot().unwrap();
        settings.api_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        settings.download_directory = folder.to_string_lossy().into_owned();
        settings.model_directories = vec![settings.download_directory.clone()];
        settings.image_profiles.push(crate::settings::ImageProfile {
            image_size: None, id: "current-profile".into(), api_alias: "image-tool".into(), name: "Image tool".into(),
            image_model_id: id.clone(), enabled: false, is_default: false,
        });
        core.persist_settings(settings).unwrap();
        core.start_runner().unwrap();
        let executor = ImageExecutor::from_core(&core);
        let library_settings = core.settings_snapshot().unwrap();
        let model = || crate::downloads::images::library_resolve(&library_settings, &id).unwrap();
        let native = model();
        assert_eq!(resolve_image_size(&library_settings,"image-tool",&native,None,Some("current-profile")).unwrap(),ImageSize {width:native.width,height:native.height});
        let mut with_defaults=library_settings.clone();
        with_defaults.image_profiles[0].image_size=Some(ImageSize {width:512,height:384});
        assert_eq!(resolve_image_size(&with_defaults,"image-tool",&native,None,Some("current-profile")).unwrap(),ImageSize {width:512,height:384});
        let accepted=resolve_image_size(&with_defaults,"image-tool",&native,None,Some("current-profile")).unwrap();
        with_defaults.image_profiles[0].image_size=Some(ImageSize {width:768,height:512});
        assert_eq!(resolve_image_size(&with_defaults,"image-tool",&native,Some(accepted),Some("current-profile")).unwrap(),accepted);
        assert_eq!(resolve_image_size(&with_defaults,"image-tool",&native,None,Some("current-profile")).unwrap(),ImageSize {width:768,height:512});
        assert_eq!(resolve_image_size(&with_defaults,"image-tool",&native,Some(ImageSize {width:256,height:256}),Some("current-profile")).unwrap(),ImageSize {width:256,height:256});
        assert!(resolve_image_size(&with_defaults,"image-tool",&native,None,Some("replaced-profile")).is_err());
        let (cancel, mut receiver) = watch::channel(true);
        let cancelled = generate(&executor, "image-tool", model(), "A coast".into(), None,
            None, false, Some("current-profile".into()), &mut receiver, |_, _, _| {}).await.unwrap_err();
        assert_eq!(cancelled, "Cancelled");
        cancel.send_replace(false);
        let stale = generate(&executor, "image-tool", model(), "A coast".into(), None,
            None, false, Some("replaced-profile".into()), &mut receiver, |_, _, _| {}).await.unwrap_err();
        assert!(stale.contains("configuration changed"), "{stale}");
        let hidden_public = generate(&executor, "image-tool", model(), "A coast".into(), None,
            None, true, Some("current-profile".into()), &mut receiver, |_, _, _| {}).await.unwrap_err();
        assert!(hidden_public.contains("API access was disabled"), "{hidden_public}");
        let unavailable = generate(&executor, "image-tool", model(), "A coast".into(), None,
            None, false, Some("current-profile".into()), &mut receiver, |_, _, _| {}).await.unwrap_err();
        assert!(unavailable.contains("runtime is unavailable"), "private local tools may use hidden profiles but still require their runtime: {unavailable}");
        assert!(!core.image_active.load(Ordering::Acquire));
        assert!(core.image_jobs.snapshot().is_none());
        let (api, _) = core.runner.lock().unwrap().model_control().unwrap();
        assert!(api.admit_image().is_ok(), "failed tool preparation must not strand exclusive provider admission");
        drop(api);
        core.stop_runner().unwrap();
        assert!(!core.is_runner_running());
        drop(core);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn device_selection_matches_physical_identity_across_backends() {
        let sample = gpu_memory::GpuMemorySnapshot {
            id: "/sys/devices/0000:03:00.0".into(), name: "GPU".into(),
            memory_kind: gpu_memory::MemoryKind::Dedicated,
            total_bytes: None, used_bytes: None, available_bytes: None,
            utilization_percent: None, temperature_celsius: None, power_watts: None,
        };
        let mut settings = Settings { device: "CUDA1".into(),
            device_identities: vec!["cuda:pci:0000:03:00.0".into()], ..Settings::default() };
        assert_eq!(selected_image_gpu(&settings, std::slice::from_ref(&sample)), Ok(true));
        settings.device_identities = vec!["cuda:pci:0000:04:00.0".into()];
        assert!(selected_image_gpu(&settings, std::slice::from_ref(&sample)).is_err());
        settings.device_identities.clear();
        assert!(selected_image_gpu(&settings, std::slice::from_ref(&sample)).is_err());
        settings.device = "CUDA0".into();
        assert_eq!(selected_image_gpu(&settings, std::slice::from_ref(&sample)), Ok(true));
        assert!(selected_image_gpu(&settings, &[sample.clone(), sample]).is_err());
        settings.device = "none".into();
        assert_eq!(selected_image_gpu(&settings, &[]), Ok(false));
        settings.device.clear();
        assert_eq!(selected_image_gpu(&settings, &[]), Ok(true));
    }

    #[test]
    fn apple_gpu_selection_requires_the_saved_unified_device() {
        let mut sample = gpu_memory::GpuMemorySnapshot {
            id: "transient-metal-id".into(), name: "Apple M1 Max".into(),
            memory_kind: gpu_memory::MemoryKind::Unified,
            total_bytes: None, used_bytes: None, available_bytes: None,
            utilization_percent: None, temperature_celsius: None, power_watts: None,
        };
        let settings = Settings {device: "MTL0".into(),
            device_identities: vec!["metal:built-in:Apple M1 Max".into()], ..Settings::default()};
        assert_eq!(selected_image_gpu(&settings, std::slice::from_ref(&sample)), Ok(true));
        sample.name = "Another GPU".into();
        assert!(selected_image_gpu(&settings, &[sample]).is_err());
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
