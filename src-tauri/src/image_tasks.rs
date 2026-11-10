use crate::{
    downloads::images::InstalledImageModel, gpu_memory, image_generation as engine, model_api,
    provider_control, runner, settings::Settings, CoreState,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::watch;

// Colons are invalid in text profile aliases. Older chat sessions retain their
// original model fields, and the image route always resolves a catalog ID.
pub(crate) const ALIAS_PREFIX: &str = "image:";
const MIB: u64 = 1024 * 1024;

pub(crate) fn lock_model_files(core: &CoreState, exclusive: bool) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(core.data_dir.join("image-model-files.lock"))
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
    _job: ImageJob,
    _provider: Option<model_api::ImageAdmission>,
    backend: Option<String>,
}

fn admit(core: &CoreState) -> Result<Admission, String> {
    let _operation = core
        .operation_gate
        .lock()
        .map_err(|_| "Provider operation unavailable")?;
    if core.image_active.swap(true, Ordering::AcqRel) {
        return Err("An image is already being generated on this computer.".into());
    }
    let job = ImageJob(core.image_active.clone());
    let mut runner = core
        .runner
        .lock()
        .map_err(|_| "Provider state unavailable")?;
    let (provider, backend) = if runner.running() {
        let (api, backend) = runner.model_control()?;
        (Some(api.admit_image()?), Some(backend))
    } else {
        (None, None)
    };
    Ok(Admission {
        _provider: provider,
        _job: job,
        backend,
    })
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

fn choose_backend(
    settings: &Settings,
    backends: &[engine::ImageBackend],
    weights: u64,
    complete_checkpoint: bool,
    use_available_memory: bool,
) -> Option<engine::ImageBackend> {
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
    // Complete catalog checkpoints use floating-point tensors. Quantized
    // component sets also need headroom for buffers expanded by the backend.
    let working_set = if complete_checkpoint {
        weights.saturating_add(1536 * MIB)
    } else {
        weights.saturating_mul(2).saturating_add(2048 * MIB)
    };
    if settings.device != "none" && backends.contains(&Metal) && working_set <= ram_budget {
        return Some(Metal);
    }
    if settings.device != "none"
        && backends.contains(&Vulkan)
        && weights.saturating_add(1024 * MIB) <= ram_budget
    {
        let devices = gpu_memory::sample();
        // A native ordinal alone cannot identify the adapter being measured.
        // Accelerate automatically only when the host reports one GPU.
        if let [device] = devices.as_slice() {
            if device.memory_kind == gpu_memory::MemoryKind::Dedicated {
                if let (Some(total), Some(free)) = (
                    device.total_bytes,
                    device.available_bytes.or_else(|| {
                        device
                            .used_bytes
                            .map(|used| device.total_bytes.unwrap_or(0).saturating_sub(used))
                    }),
                ) {
                    let (reserve, limit) =
                        runner::fit_vram_budget(settings, total).unwrap_or((0, total));
                    let usable = if use_available_memory { free } else { total };
                    if working_set <= usable.saturating_sub(reserve).min(limit) {
                        return Some(Vulkan);
                    }
                }
            }
        }
    }
    (backends.contains(&Cpu) && working_set <= ram_budget).then_some(Cpu)
}

pub(crate) async fn generate(
    core: &CoreState,
    model: InstalledImageModel,
    prompt: String,
    input: Option<PathBuf>,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32) + Send,
) -> Result<Vec<u8>, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    if input.is_some() && !model.supports_edit {
        return Err("This model generates images from text. Choose a model with image editing to use an attachment.".into());
    }
    let settings = core.settings_snapshot()?;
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
    let admission = tokio::task::spawn_blocking(move || admit(&owner))
        .await
        .map_err(|_| "Image admission stopped.")??;
    let _files = lock_model_files(core, false)?;
    let mut backends = engine::available_backends(&resources);
    if backends.is_empty() {
        return Err(
            "The image generation runtime is unavailable. Reinstall or update hStudio.".into(),
        );
    }
    let weights = weights_bytes(&model_files)?;
    if weights != model.size_bytes {
        return Err("An image model file has changed. Download the model again.".into());
    }
    if settings.device != "none" && backends.contains(&engine::ImageBackend::Vulkan) {
        let usable = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            available = engine::supports_device(&resources, engine::ImageBackend::Vulkan) => available,
        };
        if !usable {
            backends.retain(|backend| *backend != engine::ImageBackend::Vulkan);
        }
    }
    let mut backend = choose_backend(
        &settings,
        &backends,
        weights,
        model.complete_checkpoint,
        true,
    );
    if backend.is_none()
        && choose_backend(
            &settings,
            &backends,
            weights,
            model.complete_checkpoint,
            false,
        )
        .is_some()
    {
        if let Some(endpoint) = admission.backend.as_deref() {
            while !*cancel.borrow() && provider_control::release_for_image(endpoint).await? {
                backend = choose_backend(
                    &settings,
                    &backends,
                    weights,
                    model.complete_checkpoint,
                    true,
                );
                if backend.is_some() {
                    break;
                }
            }
        }
    }
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let backend = backend.ok_or("Not enough memory is available for this image model. Close other applications, choose a smaller model, or review Memory protection in Settings.")?;
    core.log(
        "info",
        format!(
            "Generating an image with {} using {:?}",
            model.name, backend
        ),
    );
    let request = engine::ImageRequest {
        prompt,
        width: model.width,
        height: model.height,
        steps: model.steps,
        seed: None,
        guidance: Some(model.guidance),
        input_image: input,
    };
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
