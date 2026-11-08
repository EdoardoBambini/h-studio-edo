//! Availability-based recommendations, not unmeasured performance claims.
use super::runtime_selection::{
    RuntimeCapabilities, RuntimeDevice, RuntimeDevices, RuntimeRecommendation,
};
use crate::{
    gpu_memory::{GpuMemorySnapshot, MemoryKind},
    settings::{Settings, VulkanMemoryWorkaround},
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
        let pci_samples = samples.iter().filter(|sample| device.hardware_id.as_deref().is_some_and(|id| id.strip_prefix("pci:").is_some_and(|pci| std::path::Path::new(&sample.id).file_name().is_some_and(|name|name == pci)))).collect::<Vec<_>>();
        // Prefer direct hardware correlation. Windows sensor samples currently
        // expose an adapter LUID instead of PCI; retain the existing cautious
        // name/topology agreement in that case, without inventing an identity.
        let sensor_has_pci = samples.iter().any(|sample|std::path::Path::new(&sample.id).file_name().and_then(|name|name.to_str()).is_some_and(|name|name.len()==12 && name.as_bytes()[4]==b':' && name.as_bytes()[7]==b':' && name.as_bytes()[10]==b'.'));
        let matching: Vec<_> = if pci_samples.is_empty() && (device.hardware_id.is_none() || !sensor_has_pci) {
            samples.iter().filter(|sample|same_name(&device.name,&sample.name)).collect()
        } else { pci_samples };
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
    let metal_count = devices.iter().filter(|device|device.backend == "metal").count();
    if metal_count == 1 {
        if let Some(device) = devices.iter_mut().find(|device|device.backend == "metal") {
            // Apple Silicon has one built-in unified GPU. Bind this logical
            // target to its exact, OS-confirmed name across boots; Metal's
            // IORegistry ID is not promised persistent. This is deliberately
            // not a PCI/UUID/physical cross-backend hardware identity.
            let matching = samples.iter().filter(|sample|sample.name == device.name).collect::<Vec<_>>();
            if device.identity.is_none() && device.vendor == "apple" && matching.len() == 1 && matching[0].memory_kind == MemoryKind::Unified {
                device.identity = Some(format!("metal:built-in:{}",device.name));
            }
        }
    }
    let recommended = recommend(&devices);
    let capabilities = RuntimeCapabilities {
        vulkan_memory_workaround: devices
            .iter()
            .any(|d| d.backend == "vulkan" && d.memory_kind != "unified"),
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
    let dedicated = devices.iter().any(|d| d.memory_kind == "dedicated" && d.verification != "failed");
    // Prefer confirmed discrete VRAM on hybrid systems. An unclassified iGPU
    // must not win over a known discrete GPU solely on backend priority.
    let eligible = |d: &&RuntimeDevice| d.verification != "failed" && (!dedicated || d.memory_kind == "dedicated");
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
    // The Vulkan runtime resolves Auto independently for each device, from
    // memory topology. Overrides never depend on vendor or enumeration order.
    configure_vulkan_workaround(command, settings.vulkan_memory_workaround);
    let cuda = settings.cuda_larger_launch_queues
        && report.is_none_or(|report| {
            report
                .devices
                .iter()
                .filter(|d| d.backend == "cuda")
                .count()
                >= 2
        });
    if cuda {
        command.env("CUDA_SCALE_LAUNCH_QUEUES", "4x");
    } else {
        command.env_remove("CUDA_SCALE_LAUNCH_QUEUES");
    }
}

pub(crate) fn configure_vulkan_workaround(command: &mut Command, mode: VulkanMemoryWorkaround) {
    // Legacy ggml checks presence, so an inherited "0" must be removed too.
    command.env_remove("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM");
    command.env_remove("HSTUDIO_VULKAN_MEMORY_WORKAROUND");
    match mode {
        VulkanMemoryWorkaround::Auto => {},
        VulkanMemoryWorkaround::On => {
            command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
            command.env("HSTUDIO_VULKAN_MEMORY_WORKAROUND", "on");
        },
        VulkanMemoryWorkaround::Off => {
            command.env("HSTUDIO_VULKAN_MEMORY_WORKAROUND", "off");
        },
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
            ..Default::default()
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
    fn temporary_pressure_keeps_device_eligible_but_wrong_kernels_do_not() {
        let mut gpu=device("Vulkan0","AMD Radeon",24000);
        gpu.verification="inconclusive".into();
        assert_eq!(complete(vec![gpu.clone()],None,&[]).recommended.backend,"vulkan");
        gpu.verification="failed".into();
        assert_eq!(complete(vec![gpu],None,&[]).recommended.backend,"cpu");
    }
    #[test]
    fn apple_builtin_key_requires_one_os_confirmed_unified_gpu_and_is_not_a_hardware_uuid() {
        let sample = |name: &str,kind| GpuMemorySnapshot{id:"metal-transient-registry-id".into(),name:name.into(),memory_kind:kind,total_bytes:None,used_bytes:None,available_bytes:None,utilization_percent:None,temperature_celsius:None,power_watts:None};
        let samples=[sample("Apple M1 Max",MemoryKind::Unified)];
        let report=complete(vec![device("MTL0","Apple M1 Max",16000)],None,&samples);
        assert_eq!(report.devices[0].identity.as_deref(),Some("metal:built-in:Apple M1 Max"));
        assert!(report.devices[0].hardware_id.is_none());
        assert!(complete(vec![device("MTL0","Apple M1 Max",16000)],None,&[]).devices[0].identity.is_none());
        assert!(complete(vec![device("MTL0","Apple M1 Max",16000)],None,&[sample("Apple M1 Max",MemoryKind::Dedicated)]).devices[0].identity.is_none());
        assert!(complete(vec![device("MTL0","Apple M1 Max",16000)],None,&[sample("Apple M1 Max (different)",MemoryKind::Unified)]).devices[0].identity.is_none());
        assert!(complete(vec![device("MTL0","Apple M1 Max",16000),device("MTL1","Apple M1 Max",16000)],None,&samples).devices.iter().all(|device|device.identity.is_none()));
        assert!(complete(vec![device("MTL0","Apple M1 Max",16000)],None,&[samples[0].clone(),samples[0].clone()]).devices[0].identity.is_none());
    }
    #[test]
    fn pci_correlation_wins_over_names_and_never_matches_a_different_slot() {
        let sample=GpuMemorySnapshot{id:"/sys/devices/0000:03:00.0".into(),name:"Sensor name".into(),memory_kind:MemoryKind::Dedicated,total_bytes:None,used_bytes:None,available_bytes:None,utilization_percent:None,temperature_celsius:None,power_watts:None};
        let mut gpu=device("Vulkan0","A different backend description",16000);gpu.hardware_id=Some("pci:0000:03:00.0".into());
        assert_eq!(complete(vec![gpu.clone()],None,std::slice::from_ref(&sample)).devices[0].memory_kind,"dedicated");
        gpu.name=sample.name.clone();gpu.hardware_id=Some("pci:0000:04:00.0".into());
        assert_eq!(complete(vec![gpu],None,&[sample]).devices[0].memory_kind,"unknown");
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
            vulkan_memory_workaround: VulkanMemoryWorkaround::On,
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
        s.vulkan_memory_workaround = VulkanMemoryWorkaround::Auto;
        let mut command = Command::new("fixture");
        launch_tweaks(&mut command, &s, Some(&r));
        assert!(command.get_envs().all(|(_, v)| v.is_none()));
    }
    #[test]
    fn vulkan_allocation_modes_do_not_confuse_off_with_a_present_zero_flag() {
        for mode in [VulkanMemoryWorkaround::Auto, VulkanMemoryWorkaround::On, VulkanMemoryWorkaround::Off] {
            let mut command = Command::new("fixture");
            command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "0");
            command.env("HSTUDIO_VULKAN_MEMORY_WORKAROUND", "on");
            configure_vulkan_workaround(&mut command, mode);
            let env = command.get_envs().map(|(key,value)|(key.to_string_lossy().into_owned(),value.map(|value|value.to_string_lossy().into_owned()))).collect::<std::collections::BTreeMap<_,_>>();
            assert_eq!(env["GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM"].as_deref(), (mode == VulkanMemoryWorkaround::On).then_some("1"));
            assert_eq!(env["HSTUDIO_VULKAN_MEMORY_WORKAROUND"].as_deref(), match mode {VulkanMemoryWorkaround::Auto=>None,VulkanMemoryWorkaround::On=>Some("on"),VulkanMemoryWorkaround::Off=>Some("off")});
        }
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
        assert!(r.capabilities.vulkan_memory_workaround);
        let r = complete(
            vec![device("Vulkan0", "AMD Radeon APU", 32000)],
            None,
            &samples,
        );
        assert_eq!(r.recommended.device_ids, ["Vulkan0"]);
        assert!(!r.capabilities.vulkan_memory_workaround);
        let mut command = Command::new("fixture");
        launch_tweaks(
            &mut command,
            &Settings {
                vulkan_memory_workaround: VulkanMemoryWorkaround::On,
                ..Settings::default()
            },
            Some(&r),
        );
        assert!(command.get_envs().any(|(key, value)| key == "HSTUDIO_VULKAN_MEMORY_WORKAROUND" && value.is_some_and(|value| value == "on")));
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
