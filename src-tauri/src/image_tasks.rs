use crate::{
    downloads::images::InstalledImageModel, gpu_memory, image_generation as engine, model_api,
    provider_control, runner, settings::Settings, CoreState,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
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
    let buffer_allowance = if complete_checkpoint { 1536 * MIB } else { 2048 * MIB };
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

pub(crate) async fn generate(
    core: &CoreState,
    model: InstalledImageModel,
    prompt: String,
    input: Option<PathBuf>,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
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
        width: model.width,
        height: model.height,
        steps: model.steps,
        seed: None,
        guidance: Some(model.guidance),
        input_image: input,
        vulkan,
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


#[cfg(test)]
mod tests {
    use super::*;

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
