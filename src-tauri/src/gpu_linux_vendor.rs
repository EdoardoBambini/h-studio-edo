//! Optional driver telemetry on Linux. Only read-only NVML/Sysman functions are
//! resolved. Driver libraries use the system dynamic-linker search, not a shell.
use super::{GpuMemorySnapshot, MemoryKind};
use std::{
    collections::HashSet,
    ffi::{c_char, c_void, CStr},
    mem::{size_of, size_of_val, zeroed},
    ptr,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
#[path = "gpu_sysman_linux.rs"]
mod intel;
#[derive(Clone, Default)]
pub(super) struct Reading {
    pub vendor: u32,
    pub pci: String,
    pub name: Option<String>,
    pub kind: Option<MemoryKind>,
    pub total: Option<u64>,
    pub used: Option<u64>,
    pub utilization: Option<f64>,
    pub temperature: Option<f64>,
    pub watts: Option<f64>,
    pub owners: HashSet<u32>,
}
struct Library(usize);
impl Library {
    fn new(name: &CStr) -> Option<Self> {
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        // Construct an owning handle only after dlopen succeeds. then_some eagerly
        // constructs and drops its argument on failure, invoking dlclose(NULL).
        (!handle.is_null()).then(|| Self(handle as usize))
    }
    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Option<T> {
        let symbol = unsafe { libc::dlsym(self.0 as _, name.as_ptr()) };
        if symbol.is_null() || size_of::<T>() != size_of_val(&symbol) {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy(&symbol) })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            libc::dlclose(self.0 as _);
        }
    }
}
struct Reader {
    nvidia: Option<Nvidia>,
    intel: Option<intel::Intel>,
    sampled: Option<Instant>,
    values: Vec<Reading>,
}
impl Reader {
    fn new() -> Self {
        Self {
            nvidia: Nvidia::new(),
            intel: intel::Intel::new(),
            sampled: None,
            values: vec![],
        }
    }
    fn refresh(&mut self) {
        if self
            .sampled
            .is_some_and(|last| last.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.sampled = Some(Instant::now());
        self.values.clear();
        if let Some(nvidia) = &self.nvidia {
            self.values.extend(nvidia.sample());
        }
        if let Some(intel) = &mut self.intel {
            self.values.extend(intel.sample());
        }
    }
}
fn reader() -> &'static Mutex<Reader> {
    static READER: OnceLock<Mutex<Reader>> = OnceLock::new();
    READER.get_or_init(|| Mutex::new(Reader::new()))
}
pub(super) fn sample() -> Vec<Reading> {
    let Ok(mut reader) = reader().lock() else {
        return vec![];
    };
    reader.refresh();
    reader.values.clone()
}
pub(super) fn owned_nvidia_pci(tree: &HashSet<u32>) -> HashSet<String> {
    sample()
        .into_iter()
        .filter(|gpu| !gpu.owners.is_disjoint(tree))
        .map(|gpu| gpu.pci)
        .collect()
}

pub(super) fn nvidia_pci() -> HashSet<String> {
    sample()
        .into_iter()
        .filter(|gpu| gpu.vendor == 0x10de)
        .map(|gpu| gpu.pci)
        .collect()
}
pub(super) fn owns_gpu(vendor: u32, drm_descriptor: bool, nvidia_allocation: bool) -> bool {
    if vendor == 0x10de {
        nvidia_allocation
    } else {
        drm_descriptor
    }
}
pub(super) fn merge(
    mut gpus: Vec<GpuMemorySnapshot>,
    values: Vec<Reading>,
) -> Vec<GpuMemorySnapshot> {
    let mut seen = HashSet::new();
    for v in values {
        if !seen.insert(v.pci.clone()) {
            continue;
        }
        let id =
            std::fs::canonicalize(std::path::Path::new("/sys/bus/pci/devices").join(&v.pci)).ok();
        let gpu = gpus.iter_mut().find(|g| {
            std::path::Path::new(&g.id)
                .file_name()
                .and_then(|s| s.to_str())
                == Some(v.pci.as_str())
        });
        if let Some(g) = gpu {
            apply(g, &v);
        } else if let Some(id) = id {
            let mut g = GpuMemorySnapshot {
                id: id.to_string_lossy().into(),
                name: v.name.clone().unwrap_or_else(|| format!("GPU ({})", v.pci)),
                memory_kind: MemoryKind::Unknown,
                total_bytes: None,
                used_bytes: None,
                available_bytes: None,
                utilization_percent: None,
                temperature_celsius: None,
                power_watts: None,
            };
            apply(&mut g, &v);
            gpus.push(g);
        }
    }
    gpus.sort_by(|a, b| a.id.cmp(&b.id));
    gpus
}
fn apply(g: &mut GpuMemorySnapshot, v: &Reading) {
    if let Some(name) = v.name.as_ref().filter(|name| !name.is_empty()) {
        g.name = name.clone();
    }
    if let Some(kind) = v.kind {
        g.memory_kind = kind;
    }
    if g.memory_kind == MemoryKind::Dedicated {
        let (total, used, free) =
            super::validated_memory(v.total.or(g.total_bytes), v.used.or(g.used_bytes));
        g.total_bytes = total;
        g.used_bytes = used;
        g.available_bytes = free;
    } else if g.memory_kind == MemoryKind::Unified {
        g.total_bytes = None;
        g.used_bytes = None;
        g.available_bytes = None;
    }
    g.utilization_percent = v.utilization.or(g.utilization_percent);
    g.temperature_celsius = v.temperature.or(g.temperature_celsius);
    g.power_watts = v.watts.or(g.power_watts);
}
type Handle = *mut c_void;
type Init = unsafe extern "C" fn() -> u32;
type Shutdown = unsafe extern "C" fn() -> u32;
type Count = unsafe extern "C" fn(*mut u32) -> u32;
type Device = unsafe extern "C" fn(u32, *mut Handle) -> u32;
type Pci = unsafe extern "C" fn(Handle, *mut PciInfo) -> u32;
type Query = unsafe extern "C" fn(Handle, *mut u32) -> u32;
type Temperature = unsafe extern "C" fn(Handle, u32, *mut u32) -> u32;
type Utilization = unsafe extern "C" fn(Handle, *mut Util) -> u32;
type Memory = unsafe extern "C" fn(Handle, *mut MemoryInfo) -> u32;
type Name = unsafe extern "C" fn(Handle, *mut c_char, u32) -> u32;
type Processes = unsafe extern "C" fn(Handle, *mut u32, *mut ProcessInfo) -> u32;
#[derive(Clone, Copy)]
#[repr(C)]
struct ProcessInfo {
    pid: u32,
    used_memory: u64,
    gpu_instance: u32,
    compute_instance: u32,
}
fn process_owners(query: Option<Processes>, device: Handle) -> HashSet<u32> {
    let Some(query) = query else {
        return HashSet::new();
    };
    for _ in 0..3 {
        unsafe {
            let mut count = 0;
            let status = query(device, &mut count, ptr::null_mut());
            if ![0, 7].contains(&status) || count == 0 || count > 4096 {
                return HashSet::new();
            }
            let mut values = vec![zeroed::<ProcessInfo>(); count as usize];
            let capacity = values.len();
            let status = query(device, &mut count, values.as_mut_ptr());
            if status == 7 {
                continue;
            }
            if status != 0 || count as usize > capacity {
                return HashSet::new();
            }
            return values
                .into_iter()
                .take(count as usize)
                .filter(|v| v.pid > 0 && v.used_memory > 0 && v.used_memory != u64::MAX)
                .map(|v| v.pid)
                .collect();
        }
    }
    HashSet::new()
}

#[repr(C)]
struct PciInfo {
    legacy: [c_char; 16],
    domain: u32,
    bus: u32,
    device: u32,
    id: u32,
    subsystem: u32,
    bus_id: [c_char; 32],
}
#[repr(C)]
struct Util {
    gpu: u32,
    memory: u32,
}
#[repr(C)]
struct MemoryInfo {
    total: u64,
    free: u64,
    used: u64,
}
struct Nvidia {
    _library: Library,
    shutdown: Shutdown,
    count: Count,
    device: Device,
    pci: Pci,
    power: Option<Query>,
    temp: Option<Temperature>,
    util: Option<Utilization>,
    memory: Option<Memory>,
    name: Option<Name>,
    compute: Option<Processes>,
    graphics: Option<Processes>,
}
impl Nvidia {
    fn new() -> Option<Self> {
        let library = Library::new(c"libnvidia-ml.so.1")?;
        unsafe {
            let init: Init = library.symbol(c"nvmlInit_v2")?;
            let shutdown = library.symbol(c"nvmlShutdown")?;
            let count = library.symbol(c"nvmlDeviceGetCount_v2")?;
            let device = library.symbol(c"nvmlDeviceGetHandleByIndex_v2")?;
            let pci = library.symbol(c"nvmlDeviceGetPciInfo_v3")?;
            let power = library.symbol(c"nvmlDeviceGetPowerUsage");
            let temp = library.symbol(c"nvmlDeviceGetTemperature");
            let util = library.symbol(c"nvmlDeviceGetUtilizationRates");
            let memory = library.symbol(c"nvmlDeviceGetMemoryInfo");
            let name = library.symbol(c"nvmlDeviceGetName");
            let compute = library.symbol(c"nvmlDeviceGetComputeRunningProcesses_v2");
            let graphics = library.symbol(c"nvmlDeviceGetGraphicsRunningProcesses_v2");
            if init() != 0 {
                return None;
            }
            Some(Self {
                _library: library,
                shutdown,
                count,
                device,
                pci,
                power,
                temp,
                util,
                memory,
                name,
                compute,
                graphics,
            })
        }
    }
    fn sample(&self) -> Vec<Reading> {
        let mut output = vec![];
        unsafe {
            let mut count = 0;
            if (self.count)(&mut count) != 0 || count > 128 {
                return output;
            }
            for index in 0..count {
                let mut device = ptr::null_mut();
                let mut pci: PciInfo = zeroed();
                if (self.device)(index, &mut device) != 0
                    || device.is_null()
                    || (self.pci)(device, &mut pci) != 0
                {
                    continue;
                }
                let Some(address) = pci_address(&pci) else {
                    continue;
                };
                let mut power = 0;
                let mut temperature = 0;
                let mut util: Util = zeroed();
                let mut memory: MemoryInfo = zeroed();
                let mut name = [0 as c_char; 96];
                let (total, used, _free) =
                    if self.memory.is_some_and(|get| get(device, &mut memory) == 0) {
                        super::validated_memory(
                            (memory.total != u64::MAX).then_some(memory.total),
                            (memory.used != u64::MAX).then_some(memory.used),
                        )
                    } else {
                        (None, None, None)
                    };
                output.push(Reading {
                    vendor: 0x10de,
                    pci: address,
                    name: self
                        .name
                        .filter(|get| get(device, name.as_mut_ptr(), name.len() as u32) == 0)
                        .and_then(|_| c_string(&name)),
                    kind: total.map(|_| MemoryKind::Dedicated),
                    total,
                    used,
                    watts: self
                        .power
                        .filter(|get| get(device, &mut power) == 0)
                        .map(|_| f64::from(power) / 1000.0),
                    temperature: self
                        .temp
                        .filter(|get| get(device, 0, &mut temperature) == 0)
                        .and_then(|_| (temperature <= 200).then_some(f64::from(temperature))),
                    utilization: self
                        .util
                        .filter(|get| get(device, &mut util) == 0)
                        .and_then(|_| (util.gpu <= 100).then_some(f64::from(util.gpu))),
                    owners: process_owners(self.compute, device)
                        .into_iter()
                        .chain(process_owners(self.graphics, device))
                        .collect(),
                });
            }
        }
        output
    }
}
fn c_string(bytes: &[c_char]) -> Option<String> {
    let end = bytes.iter().position(|c| *c == 0)?;
    let bytes: Vec<u8> = bytes[..end].iter().map(|v| *v as u8).collect();
    String::from_utf8(bytes).ok()
}
fn pci_address(info: &PciInfo) -> Option<String> {
    let text = c_string(&info.bus_id)?;
    let (_, function) = text.rsplit_once('.')?;
    let function = u32::from_str_radix(function, 16).ok()?;
    (info.domain <= 0xffff && info.bus <= 255 && info.device <= 31 && function <= 7).then(|| {
        format!(
            "{:04x}:{:02x}:{:02x}.{function}",
            info.domain, info.bus, info.device
        )
    })
}
impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn missing_optional_driver_library_is_unavailable_without_crashing() {
        assert!(super::Library::new(c"libllama_deck_missing_driver_test.so").is_none());
    }

    use super::*;
    #[test]
    fn nvml_layout_and_pci_identity_are_exact() {
        assert_eq!(size_of::<PciInfo>(), 68);
        assert_eq!(size_of::<MemoryInfo>(), 24);
        assert_eq!(size_of::<ProcessInfo>(), 24);
        let mut pci: PciInfo = unsafe { zeroed() };
        pci.domain = 0;
        pci.bus = 7;
        pci.device = 0;
        for (i, b) in b"00000000:07:00.0".iter().enumerate() {
            pci.bus_id[i] = *b as c_char;
        }
        assert_eq!(pci_address(&pci), Some("0000:07:00.0".into()));
        pci.device = 32;
        assert_eq!(pci_address(&pci), None);
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    unsafe extern "C" fn processes(_: Handle, count: *mut u32, values: *mut ProcessInfo) -> u32 {
        if values.is_null() {
            unsafe {
                *count = 4;
            }
            return 7;
        }
        unsafe {
            for (index, (pid, used)) in [(1, 1024), (2, 0), (3, u64::MAX), (4, 2048)]
                .into_iter()
                .enumerate()
            {
                *values.add(index) = ProcessInfo {
                    pid,
                    used_memory: used,
                    gpu_instance: 0,
                    compute_instance: 0,
                };
            }
            *count = 4;
        }
        0
    }
    #[test]
    fn allocation_evidence_is_required_not_merely_an_open_device() {
        assert_eq!(
            process_owners(Some(processes), ptr::null_mut()),
            HashSet::from([1, 4])
        );
        assert!(process_owners(None, ptr::null_mut()).is_empty());
        assert!(!owns_gpu(0x10de, true, false));
        assert!(owns_gpu(0x10de, false, true));
        assert!(owns_gpu(0x1002, true, false));
    }
}
