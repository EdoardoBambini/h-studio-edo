//! Adapter-wide memory counters. Unknown values stay unknown: a process budget,
//! address-space reservation, or an APU's firmware carveout is not physical VRAM.
use serde::Serialize;
use std::collections::HashSet;

#[path = "gpu_process_usage.rs"]
mod process_usage;
#[cfg(windows)]
use process_usage::ProcessGpuUsage;
pub use process_usage::ProcessSampler;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Dedicated,
    Unified,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct GpuMemorySnapshot {
    pub id: String,
    pub name: String,
    pub memory_kind: MemoryKind,
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub utilization_percent: Option<f64>,
    pub temperature_celsius: Option<f64>,
    pub power_watts: Option<f64>,
}

/// Backend allocation guidance, separate from physical VRAM capacity and the
/// user's memory-protection policy. Missing driver limits remain unknown.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllocationLimits {
    pub budget_bytes: Option<u64>,
    pub max_allocation_bytes: Option<u64>,
}
pub fn allocation_limits(id: &str) -> AllocationLimits {
    #[cfg(target_os = "macos")]
    { platform::allocation_limits(id) }
    #[cfg(not(target_os = "macos"))]
    { let _ = id; AllocationLimits::default() }
}

pub fn topology(gpus: &[GpuMemorySnapshot]) -> MemoryKind {
    // A laptop with an iGPU and a discrete adapter has separate VRAM as well as
    // system memory. Do not fold the discrete adapter into the shared RAM bar.
    if gpus.iter().any(|g| g.memory_kind == MemoryKind::Dedicated) {
        MemoryKind::Dedicated
    } else if !gpus.is_empty() && gpus.iter().all(|g| g.memory_kind == MemoryKind::Unified) {
        MemoryKind::Unified
    } else {
        MemoryKind::Unknown
    }
}

pub fn sample() -> Vec<GpuMemorySnapshot> {
    platform::sample()
}

/// Request elevation only after the standard reader has actually failed to
/// supply GPU power. Initial counter warmup must not offer unnecessary setup.
pub fn power_access_state() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        let counters = mac_temperature::counters();
        optional_power_access(crate::power_access::enabled(),counters.checked,counters.watts)
    }
    #[cfg(not(target_os = "macos"))]
    {"unavailable"}
}
#[cfg(any(target_os = "macos",test))]
fn optional_power_access(helper:bool, checked:bool, watts:Option<f64>) -> &'static str {
    if helper {"enabled"} else if !checked || watts.is_some() {"unavailable"} else {"required"}
}

/// Only adapters actually used by the managed process tree are eligible for a
/// protective stop. An unrelated GPU running another application is excluded.
pub fn sample_for_tree(tree: &HashSet<u32>) -> Vec<GpuMemorySnapshot> {
    platform::sample_for_tree(tree)
}

#[cfg(any(target_os = "linux", windows, test))]
fn validated_memory(
    total: Option<u64>,
    used: Option<u64>,
) -> (Option<u64>, Option<u64>, Option<u64>) {
    let total = total.filter(|v| *v > 0);
    let used = used.filter(|v| total.is_none_or(|total| *v <= total));
    let available = total.zip(used).map(|(total, used)| total - used);
    (total, used, available)
}

/// WDDM GPU Engine counters are per process/engine, not an adapter-wide sum.
/// Sum clients of each physical engine, then report the busiest engine, matching
/// Task Manager's interpretation. Parallel engines can each reach 100%.
#[cfg(any(windows, test))]
fn windows_engine_utilization(luid: &str, values: &[(String, f64)]) -> Option<f64> {
    let mut engines = std::collections::HashMap::<String, f64>::new();
    for (instance, value) in values {
        if !value.is_finite() || *value < 0.0 {
            continue;
        }
        let Some((_, rest)) = instance.split_once(luid) else {
            continue;
        };
        if !rest.starts_with("_phys_") {
            continue;
        }
        let Some((engine, _)) = rest.split_once("_engtype_") else {
            continue;
        };
        if !engine.contains("_eng_") {
            continue;
        }
        *engines.entry(engine.into()).or_default() += value;
    }
    engines
        .values()
        .copied()
        .reduce(f64::max)
        .map(|v| v.clamp(0.0, 100.0))
}

#[cfg(any(windows, test))]
fn windows_owned_engine_utilization(luid: &str, values: &[(String, f64)], tree: &HashSet<u32>) -> Option<f64> {
    let engine_key = |instance: &str| -> Option<String> {
        let (_, rest) = instance.split_once(luid)?;
        if !rest.starts_with("_phys_") { return None; }
        let (engine, _) = rest.split_once("_engtype_")?;
        engine.contains("_eng_").then(|| engine.to_owned())
    };
    let mut totals = std::collections::BTreeMap::<String, f64>::new();
    for (instance, value) in values.iter().filter(|(_, value)| value.is_finite() && *value >= 0.0) {
        if let Some(engine) = engine_key(instance) { *totals.entry(engine).or_default() += value; }
    }
    let busiest = totals.iter().max_by(|a,b| a.1.total_cmp(b.1))?.0;
    // A stacked bar must use the SAME engine as the adapter total. Taking the
    // maximum of the owned processes' other engines is not an additive split.
    let owned = values.iter().filter(|(instance, value)| {
        value.is_finite() && *value >= 0.0 && engine_key(instance).as_ref() == Some(busiest)
            && instance.strip_prefix("pid_").and_then(|rest| rest.split('_').next())
                .and_then(|pid| pid.parse::<u32>().ok()).is_some_and(|pid| tree.contains(&pid))
    }).map(|(_,value)| *value).sum::<f64>();
    Some(owned.clamp(0.0, 100.0))
}

#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
#[cfg_attr(all(test, not(target_os = "linux")), allow(dead_code))]
#[path = "gpu_linux_vendor.rs"]
mod linux_vendor;

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::{
        collections::HashMap,
        fs,
        os::fd::AsRawFd,
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
    };

    fn read_num(path: &Path) -> Option<u64> {
        fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    pub fn sample() -> Vec<GpuMemorySnapshot> {
        linux_vendor::merge(sample_drm(Path::new("/sys/class/drm")), linux_vendor::sample())
    }

    fn sample_drm(root: &Path) -> Vec<GpuMemorySnapshot> {
        let Ok(entries) = fs::read_dir(root) else {
            return vec![];
        };
        let mut seen = HashSet::new();
        let mut result = vec![];
        for entry in entries.flatten() {
            let card = entry.file_name().to_string_lossy().into_owned();
            if !card.strip_prefix("card").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
            }) {
                continue;
            }
            let Ok(device) = entry.path().join("device").canonicalize() else {
                continue;
            };
            if !seen.insert(device.clone()) {
                continue;
            }
            let kind = memory_kind(&device);
            let (total, used, available) = if kind == MemoryKind::Dedicated {
                validated_memory(
                    read_num(&device.join("mem_info_vram_total")),
                    read_num(&device.join("mem_info_vram_used")),
                )
            } else {
                (None, None, None)
            };
            let name = crate::gpu_name::resolve(&device);
            let (temperature, power) = hwmon_sensors(&device);
            result.push(GpuMemorySnapshot {
                id: device.to_string_lossy().into_owned(),
                name,
                memory_kind: kind,
                total_bytes: total,
                used_bytes: used,
                available_bytes: available,
                utilization_percent: read_num(&device.join("gpu_busy_percent"))
                    .filter(|v| *v <= 100)
                    .map(|v| v as f64),
                temperature_celsius: temperature,
                power_watts: power,
            });
        }
        result.sort_by(|a, b| a.id.cmp(&b.id));
        result
    }

    fn hwmon_sensors(device: &Path) -> (Option<f64>, Option<f64>) {
        let mut temperature = None;
        let mut power = None;
        for entry in fs::read_dir(device.join("hwmon"))
            .ok()
            .into_iter()
            .flatten()
            .flatten()
        {
            let sensor = entry.path();
            temperature = temperature.or_else(|| {
                read_num(&sensor.join("temp1_input")).map(|value| value as f64 / 1000.0)
            });
            // Linux hwmon reports actual power in microwatts. Prefer the
            // averaged reading, then instantaneous; never use a configured cap
            // or the device's rated maximum as if it were power consumption.
            power = power.or_else(|| {
                read_num(&sensor.join("power1_average"))
                    .or_else(|| read_num(&sensor.join("power1_input")))
                    .map(|value| value as f64 / 1_000_000.0)
            });
        }
        (temperature, power)
    }

    fn memory_kind(device: &Path) -> MemoryKind {
        static KINDS: OnceLock<Mutex<HashMap<PathBuf, MemoryKind>>> = OnceLock::new();
        let cache = KINDS.get_or_init(Default::default);
        if let Ok(cache) = cache.lock() {
            if let Some(kind) = cache.get(device) {
                return *kind;
            }
        }
        let driver = device
            .join("driver")
            .canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()));
        let kind = match driver.as_deref() {
            Some("amdgpu") => amd_memory_kind(device).unwrap_or(MemoryKind::Unknown),
            // Intel's integrated and discrete devices share the same driver.
            // A local-memory region is positive evidence for separate VRAM.
            Some("i915" | "xe")
                if read_num(&device.join("mem_info_vram_total")).is_some_and(|v| v > 0) =>
            {
                MemoryKind::Dedicated
            }
            _ => MemoryKind::Unknown,
        };
        // Failed permission/initialization queries may recover later.
        if kind != MemoryKind::Unknown {
            if let Ok(mut cache) = cache.lock() {
                cache.insert(device.to_path_buf(), kind);
            }
        }
        kind
    }

    #[repr(C)]
    struct AmdInfo {
        return_pointer: u64,
        return_size: u32,
        query: u32,
        query_data: [u32; 4],
    }
    #[repr(C)]
    #[derive(Default)]
    struct AmdDevicePrefix {
        first: [u32; 8],
        max_engine_clock: u64,
        max_memory_clock: u64,
        cu_active_number: u32,
        cu_ao_mask: u32,
        cu_bitmap: [[u32; 4]; 4],
        enabled_rb_pipes_mask: u32,
        num_rb_pipes: u32,
        num_hw_gfx_contexts: u32,
        pcie_gen: u32,
        ids_flags: u64,
    }

    fn amd_memory_kind(device: &Path) -> Option<MemoryKind> {
        let render = fs::read_dir(device.join("drm"))
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("renderD"))?;
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(Path::new("/dev/dri").join(render.file_name()))
            .ok()?;
        let mut info = AmdDevicePrefix::default();
        let mut query = AmdInfo {
            return_pointer: (&mut info as *mut AmdDevicePrefix) as u64,
            return_size: std::mem::size_of::<AmdDevicePrefix>() as u32,
            query: 0x16,
            query_data: [0; 4],
        };
        // Stable Linux UAPI: DRM_IOCTL_AMDGPU_INFO, _IOW('d', 0x45, drm_amdgpu_info).
        // return_size explicitly asks for only the stable prefix through ids_flags.
        let request = (1u32 << 30)
            | ((std::mem::size_of::<AmdInfo>() as u32) << 16)
            | (u32::from(b'd') << 8)
            | 0x45;
        let status = unsafe { libc::ioctl(file.as_raw_fd(), request as libc::c_ulong, &mut query) };
        (status == 0).then_some(if info.ids_flags & 1 != 0 {
            MemoryKind::Unified
        } else {
            MemoryKind::Dedicated
        })
    }

    pub fn sample_for_tree(tree: &HashSet<u32>) -> Vec<GpuMemorySnapshot> {
        let devices = owned_devices(Path::new("/proc"), Path::new("/sys/class/drm"), tree);
        let nvidia = linux_vendor::owned_nvidia_pci(tree);
        let nvidia_adapters = linux_vendor::nvidia_pci();
        sample()
            .into_iter()
            .filter(|g| {
                let pci = Path::new(&g.id).file_name().and_then(|v| v.to_str());
                let vendor = fs::read_to_string(Path::new(&g.id).join("vendor")).ok()
                    .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"),16).ok())
                    .unwrap_or_else(|| if pci.is_some_and(|pci| nvidia_adapters.contains(pci)) {0x10de} else {0});
                linux_vendor::owns_gpu(vendor, devices.contains(&g.id), pci.is_some_and(|pci| nvidia.contains(pci)))
            })
            .collect()
    }

    fn owned_devices(proc_root: &Path, drm_root: &Path, tree: &HashSet<u32>) -> HashSet<String> {
        let mut devices = HashSet::new();
        for pid in tree {
            let Ok(entries) = fs::read_dir(proc_root.join(pid.to_string()).join("fd")) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(target) = fs::read_link(entry.path()) else {
                    continue;
                };
                let Some(name) = target.file_name() else {
                    continue;
                };
                if !target.starts_with("/dev/dri") {
                    continue;
                }
                if let Ok(device) = drm_root.join(name).join("device").canonicalize() {
                    devices.insert(device.to_string_lossy().into_owned());
                }
            }
        }
        devices
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn hwmon_reads_actual_watts_with_instantaneous_fallback_and_no_cap_substitution() {
            let base = std::env::temp_dir().join(format!("h-studio-power-{}", uuid::Uuid::new_v4()));
            let sensor = base.join("hwmon/hwmon0");
            fs::create_dir_all(&sensor).unwrap();
            fs::write(sensor.join("power1_cap"), "303000000\n").unwrap();
            assert_eq!(hwmon_sensors(&base), (None, None));
            fs::write(sensor.join("temp1_input"), "32000\n").unwrap();
            fs::write(sensor.join("power1_input"), "26750000\n").unwrap();
            assert_eq!(hwmon_sensors(&base), (Some(32.0), Some(26.75)));
            fs::write(sensor.join("power1_average"), "25000000\n").unwrap();
            assert_eq!(hwmon_sensors(&base), (Some(32.0), Some(25.0)));
            fs::write(sensor.join("power1_average"), "0\n").unwrap();
            assert_eq!(hwmon_sensors(&base).1, Some(0.0));
            fs::write(sensor.join("power1_average"), "unavailable\n").unwrap();
            assert_eq!(hwmon_sensors(&base).1, Some(26.75));
            fs::remove_dir_all(&base).unwrap();
            assert_eq!(hwmon_sensors(&base), (None, None));
        }
        #[test]
        fn amd_uapi_prefix_has_stable_offsets() {
            assert_eq!(std::mem::size_of::<AmdInfo>(), 32);
            assert_eq!(std::mem::offset_of!(AmdDevicePrefix, ids_flags), 136);
            assert_eq!(std::mem::size_of::<AmdDevicePrefix>(), 144);
        }
        #[test]
        fn owned_adapters_require_a_drm_descriptor_in_the_tree() {
            use std::os::unix::fs::symlink;
            let base = std::env::temp_dir().join(format!("h-studio-gpu-{}", uuid::Uuid::new_v4()));
            let proc = base.join("proc");
            let drm = base.join("drm");
            let device = base.join("pci");
            fs::create_dir_all(proc.join("17/fd")).unwrap();
            fs::create_dir_all(drm.join("renderD128")).unwrap();
            fs::create_dir_all(&device).unwrap();
            symlink(&device, drm.join("renderD128/device")).unwrap();
            symlink("/dev/dri/renderD128", proc.join("17/fd/4")).unwrap();
            assert_eq!(
                owned_devices(&proc, &drm, &HashSet::from([17])),
                HashSet::from([device.to_string_lossy().into_owned()])
            );
            assert!(owned_devices(&proc, &drm, &HashSet::from([18])).is_empty());
            fs::remove_dir_all(base).unwrap();
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "gpu_temperature_macos.rs"]
mod mac_temperature;

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::{
        ffi::{c_char, c_void, CStr},
        sync::OnceLock,
    };
    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCopyAllDevices() -> *mut c_void;
    }
    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe fn pointer(receiver: *mut c_void, selector: &CStr) -> *mut c_void {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { send(receiver, sel_registerName(selector.as_ptr())) }
    }
    unsafe fn integer(receiver: *mut c_void, selector: &CStr) -> u64 {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u64 =
            unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        unsafe { send(receiver, sel_registerName(selector.as_ptr())) }
    }
    type Inventory = (Vec<GpuMemorySnapshot>, std::collections::HashMap<String, AllocationLimits>);
    fn inventory() -> Inventory {
        unsafe {
            let array = MTLCopyAllDevices();
            if array.is_null() {
                return Default::default();
            }
            let count = integer(array, c"count").min(128);
            let at: unsafe extern "C" fn(*mut c_void, *mut c_void, u64) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let mut result = vec![];
            let mut limits = std::collections::HashMap::new();
            for index in 0..count {
                let device = at(array, sel_registerName(c"objectAtIndex:".as_ptr()), index);
                if device.is_null() {
                    continue;
                }
                let string = pointer(device, c"name");
                let utf8 = pointer(string, c"UTF8String") as *const c_char;
                let name = if utf8.is_null() {
                    "GPU".into()
                } else {
                    CStr::from_ptr(utf8).to_string_lossy().into_owned()
                };
                let unified = integer(device, c"hasUnifiedMemory") & 0xff != 0;
                let id = format!("metal-{}", integer(device, c"registryID"));
                limits.insert(id.clone(), AllocationLimits {
                    budget_bytes: Some(integer(device, c"recommendedMaxWorkingSetSize")).filter(|n| *n > 0),
                    max_allocation_bytes: Some(integer(device, c"maxBufferLength")).filter(|n| *n > 0),
                });
                result.push(GpuMemorySnapshot {
                    id,
                    name,
                    memory_kind: if unified {
                        MemoryKind::Unified
                    } else {
                        MemoryKind::Dedicated
                    },
                    // Metal currentAllocatedSize is process-local, and its
                    // recommended working-set budget is not physical capacity.
                    total_bytes: None,
                    used_bytes: None,
                    available_bytes: None,
                    utilization_percent: None,
                    temperature_celsius: None,
                    power_watts: None,
                });
            }
            let release: unsafe extern "C" fn(*mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            release(array, sel_registerName(c"release".as_ptr()));
            (result, limits)
        }
    }
    fn cached_inventory() -> &'static Inventory {
        static GPUS: OnceLock<Inventory> = OnceLock::new();
        GPUS.get_or_init(inventory)
    }
    pub fn allocation_limits(id: &str) -> AllocationLimits {
        cached_inventory().1.get(id).copied().unwrap_or_default()
    }
    pub fn sample() -> Vec<GpuMemorySnapshot> {
        let mut gpus = cached_inventory().0.clone();
        if let Some(gpu) = gpus.first_mut() {
            let sample = crate::power_access::sample();
            let counters = mac_temperature::counters();
            gpu.power_watts = counters.watts.or(sample.watts);
            gpu.utilization_percent = counters.utilization.or(sample.utilization_percent);
            gpu.temperature_celsius = mac_temperature::sample();
        }
        gpus
    }
    pub fn sample_for_tree(_: &HashSet<u32>) -> Vec<GpuMemorySnapshot> {
        vec![]
    }
}

#[cfg(windows)]
#[path = "gpu_memory_windows.rs"]
mod platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::*;
    pub fn sample() -> Vec<GpuMemorySnapshot> {
        vec![]
    }
    pub fn sample_for_tree(_: &HashSet<u32>) -> Vec<GpuMemorySnapshot> {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn metal_allocation_guidance_is_separate_from_physical_capacity() {
        for device in super::sample() {
            let limits = super::allocation_limits(&device.id);
            assert!(limits.budget_bytes.is_some_and(|bytes| bytes > 0));
            assert!(limits.max_allocation_bytes.is_some_and(|bytes| bytes >= 256 * 1024 * 1024));
            assert!(device.total_bytes.is_none(), "A recommended working set is not physical VRAM");
        }
        assert!(super::allocation_limits("not-a-real-device").budget_bytes.is_none());
    }
    use super::*;
    fn gpu(kind: MemoryKind) -> GpuMemorySnapshot {
        GpuMemorySnapshot {
            id: "x".into(),
            name: "GPU".into(),
            memory_kind: kind,
            total_bytes: None,
            used_bytes: None,
            available_bytes: None,
            utilization_percent: None,
            temperature_celsius: None,
            power_watts: None,
        }
    }
    #[test]
    fn power_elevation_is_only_offered_after_a_completed_missing_reading() {
        assert_eq!(optional_power_access(false,false,None),"unavailable");
        assert_eq!(optional_power_access(false,true,Some(0.0)),"unavailable");
        assert_eq!(optional_power_access(false,true,None),"required");
        assert_eq!(optional_power_access(true,false,None),"enabled");
    }
    #[test]
    fn windows_utilization_uses_busiest_engine_after_adding_processes() {
        let luid = "luid_0x00000000_0x00001234";
        let values = vec![
            (format!("pid_1_{luid}_phys_0_eng_0_engtype_Compute"), 40.0),
            (format!("pid_2_{luid}_phys_0_eng_0_engtype_Compute"), 35.5),
            (format!("pid_1_{luid}_phys_0_eng_1_engtype_3D"), 60.0),
            (
                "pid_1_luid_0x00000000_0x000012345_phys_0_eng_0_engtype_Compute".into(),
                99.0,
            ),
            (
                format!("pid_3_{luid}_phys_0_eng_0_engtype_Compute"),
                f64::NAN,
            ),
        ];
        assert_eq!(windows_engine_utilization(luid, &values), Some(75.5));
        assert_eq!(windows_owned_engine_utilization(luid, &values, &HashSet::from([1])), Some(40.0));
        assert_eq!(windows_owned_engine_utilization(luid, &values, &HashSet::from([2])), Some(35.5));
        assert_eq!(windows_owned_engine_utilization(luid, &values, &HashSet::from([99])), Some(0.0));
        assert_eq!(windows_owned_engine_utilization(luid, &[], &HashSet::from([1])), None);
        assert_eq!(windows_owned_engine_utilization(luid, &[
            (format!("pid_1_{luid}_phys_0_eng_0_engtype_compute"), 20.0),
            (format!("pid_2_{luid}_phys_0_eng_0_engtype_compute"), 80.0),
            (format!("pid_1_{luid}_phys_0_eng_1_engtype_3d"), 75.0),
        ], &HashSet::from([1])), Some(20.0), "Own 3D usage must not be subtracted from the adapter's busy compute engine");
        assert_eq!(windows_engine_utilization(luid, &[]), None);
        assert_eq!(
            windows_engine_utilization(
                luid,
                &[(format!("pid_1_{luid}_phys_0_eng_0_engtype_Compute"), 0.0)]
            ),
            Some(0.0)
        );
        assert_eq!(
            windows_engine_utilization(
                luid,
                &[(format!("pid_1_{luid}_phys_0_eng_0_engtype_Compute"), 100.2)]
            ),
            Some(100.0)
        );
    }
    #[test]
    fn topology_never_labels_a_mixed_or_unidentified_machine_as_shared_only() {
        assert_eq!(topology(&[gpu(MemoryKind::Unified)]), MemoryKind::Unified);
        assert_eq!(
            topology(&[gpu(MemoryKind::Unified), gpu(MemoryKind::Dedicated)]),
            MemoryKind::Dedicated
        );
        assert_eq!(
            topology(&[gpu(MemoryKind::Unified), gpu(MemoryKind::Unknown)]),
            MemoryKind::Unknown
        );
        assert_eq!(topology(&[]), MemoryKind::Unknown);
    }
    #[test]
    fn invalid_driver_counters_remain_unknown_instead_of_saturating_to_zero_free() {
        assert_eq!(validated_memory(Some(8), Some(9)), (Some(8), None, None));
        assert_eq!(validated_memory(None, Some(0)), (None, Some(0), None));
        assert_eq!(
            validated_memory(Some(8), Some(7)),
            (Some(8), Some(7), Some(1))
        );
    }
}
