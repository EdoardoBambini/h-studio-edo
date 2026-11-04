//! Availability-based recommendations, not unmeasured performance claims.
use super::runtime_selection::{
    RuntimeCapabilities, RuntimeDevice, RuntimeDevices, RuntimeRecommendation,
};
use crate::{
    gpu_memory::{GpuMemorySnapshot, MemoryKind},
    settings::Settings,
};
use std::process::Command;

fn backend(id: &str) -> &'static str {
    let id = id.to_ascii_lowercase();
    for name in [
        "vulkan", "cuda", "rocm", "hip", "sycl", "mtl", "metal", "blas", "cpu",
    ] {
        if id
            .strip_prefix(name)
            .is_some_and(|suffix| suffix.bytes().all(|c| c.is_ascii_digit()))
        {
            return match name {
                "rocm" => "hip",
                "mtl" => "metal",
                "blas" => "cpu",
                name => name,
            };
        }
    }
    "other"
}

fn vendor(device: &RuntimeDevice) -> &'static str {
    let name = device.name.to_ascii_lowercase();
    if device.backend == "cuda"
        || ["nvidia", "geforce", "quadro", "tesla"]
            .iter()
            .any(|part| name.contains(part))
    {
        "nvidia"
    } else if device.backend == "hip" || name.contains("amd") || name.contains("radeon") {
        "amd"
    } else if device.backend == "metal" && name.contains("apple") {
        "apple"
    } else if device.backend == "sycl" || name.contains("intel") {
        "intel"
    } else if device.backend == "cpu" {
        "cpu"
    } else {
        "other"
    }
}

fn same_name(runtime: &str, sensor: &str) -> bool {
    let a = runtime.to_lowercase();
    let b = sensor.to_lowercase();
    a == b
        || a.strip_prefix(&b)
            .is_some_and(|suffix| suffix.starts_with([' ', '(', '[']))
        || b.strip_prefix(&a)
            .is_some_and(|suffix| suffix.starts_with([' ', '(', '[']))
}

pub(super) fn report(devices: Vec<RuntimeDevice>, warning: Option<String>) -> RuntimeDevices {
    complete(devices, warning, &crate::gpu_memory::sample())
}

fn complete(
    mut devices: Vec<RuntimeDevice>,
    warning: Option<String>,
    samples: &[GpuMemorySnapshot],
) -> RuntimeDevices {
    for device in &mut devices {
        device.backend = backend(&device.id).into();
        device.vendor = vendor(device).into();
        let matching: Vec<_> = samples
            .iter()
            .filter(|sample| same_name(&device.name, &sample.name))
            .collect();
        let kind = matching
            .first()
            .map(|sample| sample.memory_kind)
            .filter(|kind| matching.iter().all(|sample| sample.memory_kind == *kind));
        device.memory_kind = match kind {
            Some(MemoryKind::Dedicated) => "dedicated",
            Some(MemoryKind::Unified) => "unified",
            _ if device.backend == "metal" && device.vendor == "apple" => "unified",
            _ => "unknown",
        }
        .into();
    }
    let recommended = recommend(&devices);
    let capabilities = RuntimeCapabilities {
        amd_vulkan_workaround: devices
            .iter()
            .any(|d| d.backend == "vulkan" && d.vendor == "amd" && d.memory_kind == "dedicated"),
        cuda_larger_launch_queues: devices.iter().filter(|d| d.backend == "cuda").count() >= 2,
    };
    RuntimeDevices {
        devices,
        warning,
        recommended,
        capabilities,
    }
}

fn recommend(devices: &[RuntimeDevice]) -> RuntimeRecommendation {
    let dedicated = devices.iter().any(|d| d.memory_kind == "dedicated");
    // Prefer confirmed discrete VRAM on hybrid systems. An unclassified iGPU
    // must not win over a known discrete GPU solely on backend priority.
    let eligible = |d: &&RuntimeDevice| !dedicated || d.memory_kind == "dedicated";
    let priority = |d: &RuntimeDevice| match d.backend.as_str() {
        "metal" => 100,
        "cuda" => 90,
        "sycl" => 85,
        "vulkan" => 80,
        // Vulkan remains the conservative AMD default for the tested DFlash
        // workload. HIP is offered explicitly and used if Vulkan is unavailable.
        "hip" => 70,
        _ => 0,
    };
    let Some(best) = devices
        .iter()
        .filter(eligible)
        .filter(|d| priority(d) > 0)
        .max_by_key(|d| (priority(d), d.total_memory_mib))
    else {
        return RuntimeRecommendation {
            backend: "cpu".into(),
            device_ids: vec![],
            name: "CPU".into(),
        };
    };
    // One backend only: never double-count a physical GPU exposed through both
    // CUDA/HIP and Vulkan. Explicit profiles can still choose another backend.
    let mut group: Vec<_> = devices
        .iter()
        .filter(eligible)
        .filter(|d| d.backend == best.backend)
        .collect();
    group.sort_by_key(|d| std::cmp::Reverse(d.total_memory_mib));
    RuntimeRecommendation {
        backend: best.backend.clone(),
        device_ids: group.iter().map(|d| d.id.clone()).collect(),
        name: group
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    }
}

pub(super) fn launch_tweaks(
    command: &mut Command,
    settings: &Settings,
    report: Option<&RuntimeDevices>,
) {
    // Workers inherit these process-wide, opt-in options. Gate against usable
    // hardware, not today's profiles: adding a profile is a hot catalog edit.
    let amd = settings.amd_vulkan_workaround
        && report.is_none_or(|report| {
            report
                .devices
                .iter()
                .any(|d| d.backend == "vulkan" && d.vendor == "amd" && d.memory_kind != "unified")
        });
    let cuda = settings.cuda_larger_launch_queues
        && report.is_none_or(|report| {
            report
                .devices
                .iter()
                .filter(|d| d.backend == "cuda")
                .count()
                >= 2
        });
    if amd {
        command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    } else {
        command.env_remove("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM");
    }
    if cuda {
        command.env("CUDA_SCALE_LAUNCH_QUEUES", "4x");
    } else {
        command.env_remove("CUDA_SCALE_LAUNCH_QUEUES");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device(id: &str, name: &str, memory: u64) -> RuntimeDevice {
        RuntimeDevice {
            id: id.into(),
            name: name.into(),
            backend: "other".into(),
            vendor: "other".into(),
            memory_kind: "unknown".into(),
            total_memory_mib: memory,
        }
    }
    #[test]
    fn recommendations_require_usable_devices_and_keep_backend_choices_separate() {
        let r = complete(
            vec![
                device("CUDA0", "NVIDIA RTX", 8000),
                device("Vulkan0", "NVIDIA RTX", 8000),
            ],
            None,
            &[],
        );
        assert_eq!(r.recommended.backend, "cuda");
        assert_eq!(r.recommended.device_ids, ["CUDA0"]);
        let r = complete(
            vec![
                device("ROCm0", "AMD Radeon Test XTX", 24000),
                device("Vulkan0", "AMD Radeon Test XTX", 24000),
            ],
            None,
            &[],
        );
        assert_eq!(r.recommended.backend, "vulkan");
        assert_eq!(r.recommended.device_ids, ["Vulkan0"]);
        assert_eq!(complete(vec![], None, &[]).recommended.backend, "cpu");
        assert_eq!(
            complete(
                vec![
                    device("MTL0", "Apple M1 Max", 16000),
                    device("BLAS", "Accelerate", 0)
                ],
                None,
                &[]
            )
            .recommended
            .backend,
            "metal"
        );
    }
    #[test]
    fn opt_in_tweaks_survive_hot_profile_edits_and_remove_inherited_switches() {
        let r = complete(
            vec![
                device("CUDA0", "NVIDIA A", 8000),
                device("CUDA1", "NVIDIA B", 8000),
                device("Vulkan0", "AMD Radeon", 8000),
            ],
            None,
            &[],
        );
        let mut s = Settings {
            cuda_larger_launch_queues: true,
            amd_vulkan_workaround: true,
            ..Settings::default()
        };
        let mut command = Command::new("fixture");
        launch_tweaks(&mut command, &s, Some(&r));
        let env = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(env["CUDA_SCALE_LAUNCH_QUEUES"].as_deref(), Some("4x"));
        assert_eq!(
            env["GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM"].as_deref(),
            Some("1")
        );
        s.device = "none".into();
        let mut command = Command::new("fixture");
        launch_tweaks(&mut command, &s, Some(&r));
        assert!(
            command.get_envs().all(|(_, v)| v.is_some()),
            "Opt-in flags must remain available to later hot-added profiles"
        );
        // Custom engines own startup enumeration. Keep an explicit opt-in that
        // Settings offered after a successful standalone device probe.
        let mut custom = Command::new("fixture");
        launch_tweaks(&mut custom, &s, None);
        assert!(custom.get_envs().all(|(_, value)| value.is_some()));
        s.cuda_larger_launch_queues = false;
        s.amd_vulkan_workaround = false;
        let mut command = Command::new("fixture");
        launch_tweaks(&mut command, &s, Some(&r));
        assert!(command.get_envs().all(|(_, v)| v.is_none()));
    }
    #[test]
    fn dedicated_topology_wins_over_unknown_or_unified_hybrid_adapters() {
        let sample = |name: &str, kind| GpuMemorySnapshot {
            id: name.into(),
            name: name.into(),
            memory_kind: kind,
            total_bytes: None,
            used_bytes: None,
            available_bytes: None,
            utilization_percent: None,
            temperature_celsius: None,
            power_watts: None,
        };
        let samples = [
            sample("AMD Radeon Test XTX", MemoryKind::Dedicated),
            sample("AMD Radeon APU", MemoryKind::Unified),
        ];
        let r = complete(
            vec![
                device("Vulkan0", "AMD Radeon Test XTX (RADV NAVI21)", 24000),
                device("SYCL0", "Intel unclassified iGPU", 16000),
                device("Vulkan1", "AMD Radeon APU", 32000),
            ],
            None,
            &samples,
        );
        assert_eq!(r.recommended.device_ids, ["Vulkan0"]);
        assert!(r.capabilities.amd_vulkan_workaround);
        let r = complete(
            vec![device("Vulkan0", "AMD Radeon APU", 32000)],
            None,
            &samples,
        );
        assert_eq!(r.recommended.device_ids, ["Vulkan0"]);
        assert!(!r.capabilities.amd_vulkan_workaround);
        let mut command = Command::new("fixture");
        launch_tweaks(
            &mut command,
            &Settings {
                amd_vulkan_workaround: true,
                ..Settings::default()
            },
            Some(&r),
        );
        assert!(command.get_envs().all(|(_, value)| value.is_none()));
    }
    #[test]
    fn topology_matches_are_not_inferred_from_vendor_names() {
        assert!(same_name(
            "AMD Radeon Test XTX (RADV NAVI21)",
            "AMD Radeon Test XTX"
        ));
        assert!(!same_name(
            "AMD Radeon Test XTX",
            "AMD Radeon Test XT"
        ));
    }
}
