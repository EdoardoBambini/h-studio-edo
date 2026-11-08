//! WDDM's adapter counters are global; DXGI QueryVideoMemoryInfo is deliberately
//! not used because it reports the calling process's budget and allocations.
use super::*;
use std::{
    collections::HashMap,
    mem::size_of,
    ptr,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::{
    Direct3D::D3D_FEATURE_LEVEL_11_0,
    Direct3D12::{
        D3D12CreateDevice, ID3D12Device, D3D12_FEATURE_ARCHITECTURE1,
        D3D12_FEATURE_DATA_ARCHITECTURE1,
    },
    Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE},
};
use windows_sys::Win32::System::Performance::*;
#[path = "gpu_sensors_windows.rs"]
mod sensors;

#[derive(Clone)]
struct Adapter {
    gpu: GpuMemorySnapshot,
    luid: String,
    vendor: u32,
    pci: Option<sensors::PciAddress>,
}

fn inventory() -> Vec<Adapter> {
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return vec![];
        };
        let mut result = vec![];
        for index in 0..128 {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            let mut architecture = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
            let kind = if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).is_ok()
                && device.as_ref().is_some_and(|device| {
                    device
                        .CheckFeatureSupport(
                            D3D12_FEATURE_ARCHITECTURE1,
                            (&mut architecture as *mut D3D12_FEATURE_DATA_ARCHITECTURE1).cast(),
                            size_of::<D3D12_FEATURE_DATA_ARCHITECTURE1>() as u32,
                        )
                        .is_ok()
                }) {
                if architecture.UMA.as_bool() {
                    MemoryKind::Unified
                } else {
                    MemoryKind::Dedicated
                }
            } else {
                MemoryKind::Unknown
            };
            let luid = format!(
                "luid_0x{:08x}_0x{:08x}",
                desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
            );
            let end = desc
                .Description
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(desc.Description.len());
            result.push(Adapter {
                luid: luid.clone(),
                vendor: desc.VendorId,
                pci: sensors::pci_address(desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart),
                gpu: GpuMemorySnapshot {
                    id: luid,
                    name: String::from_utf16_lossy(&desc.Description[..end]),
                    memory_kind: kind,
                    total_bytes: (kind == MemoryKind::Dedicated && desc.DedicatedVideoMemory > 0)
                        .then_some(desc.DedicatedVideoMemory as u64),
                    used_bytes: None,
                    available_bytes: None,
                    utilization_percent: None,
                    temperature_celsius: None,
                    power_watts: None,
                },
            });
        }
        result
    }
}

struct Sampler {
    // Store opaque OS handles as usize so the serialized query can be moved
    // between polling threads without declaring a COM object Send.
    query: usize,
    adapter_counter: usize,
    process_counter: usize,
    engine_counter: usize,
    sensors: sensors::Reader,
    adapters: Vec<Adapter>,
    inventory_at: Instant,
    sampled_at: Option<Instant>,
    gpus: Vec<GpuMemorySnapshot>,
    owned_instances: Vec<(String, u32)>,
    engines: Vec<(String, f64)>,
    engines_complete: bool,
}

impl Sampler {
    fn new() -> Self {
        let mut query = ptr::null_mut();
        unsafe {
            PdhOpenQueryW(ptr::null(), 0, &mut query);
        }
        Self {
            query: query as usize,
            adapter_counter: add_counter(query, "\\GPU Adapter Memory(*)\\Dedicated Usage"),
            process_counter: add_counter(query, "\\GPU Process Memory(*)\\Dedicated Usage"),
            engine_counter: add_counter(query, "\\GPU Engine(*)\\Utilization Percentage"),
            sensors: sensors::Reader::new(),
            adapters: inventory(),
            inventory_at: Instant::now(),
            sampled_at: None,
            gpus: vec![],
            owned_instances: vec![],
            engines: vec![],
            engines_complete: false,
        }
    }
    fn refresh(&mut self) {
        if self
            .sampled_at
            .is_some_and(|last| last.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        self.sampled_at = Some(Instant::now());
        if self.inventory_at.elapsed() > Duration::from_secs(30) {
            self.adapters = inventory();
            self.inventory_at = Instant::now();
        }
        let counters_ready =
            self.query != 0 && unsafe { PdhCollectQueryData(self.query as _) } == 0;
        let totals = if counters_ready {
            counter_array(self.adapter_counter)
        } else {
            vec![]
        };
        let processes = if counters_ready {
            counter_array(self.process_counter)
        } else {
            vec![]
        };
        let (engines, engines_complete) = if counters_ready {
            percent_counter_array(self.engine_counter)
        } else {
            (vec![], false)
        };
        self.sensors
            .refresh(self.adapters.iter().map(|a| (a.vendor, a.pci)));
        self.gpus = self
            .adapters
            .iter()
            .map(|adapter| {
                let mut gpu = adapter.gpu.clone();
                gpu.utilization_percent = windows_engine_utilization(&adapter.luid, &engines);
                if let Some(reading) = adapter.pci.and_then(|pci| self.sensors.get(pci)) {
                    gpu.power_watts = reading.power_watts;
                    gpu.temperature_celsius = reading.temperature_celsius;
                }
                if gpu.memory_kind == MemoryKind::Dedicated {
                    // The physical-adapter suffix distinguishes linked nodes. Sum
                    // global nodes once, never the per-process allocations.
                    let values: Vec<u64> = totals
                        .iter()
                        .filter(|(name, _)| instance_luid(name).as_deref() == Some(&adapter.luid))
                        .map(|(_, value)| *value)
                        .collect();
                    let used = (!values.is_empty())
                        .then(|| values.into_iter().fold(0u64, u64::saturating_add));
                    (gpu.total_bytes, gpu.used_bytes, gpu.available_bytes) =
                        validated_memory(gpu.total_bytes, used);
                }
                gpu
            })
            .collect();
        self.owned_instances = processes
            .into_iter()
            .filter_map(|(name, value)| {
                if value == 0 {
                    return None;
                }
                Some((instance_luid(&name)?, instance_pid(&name)?))
            })
            .collect();
        self.engines = engines;
        self.engines_complete = engines_complete;
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                PdhCloseQuery(self.query as _);
            }
        }
    }
}

fn add_counter(query: PDH_HQUERY, path: &str) -> usize {
    if query.is_null() {
        return 0;
    }
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut counter = ptr::null_mut();
    if unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) } == 0 {
        counter as usize
    } else {
        0
    }
}

fn counter_array(counter: usize) -> Vec<(String, u64)> {
    formatted_counter_array(counter, PDH_FMT_LARGE, None, |value| {
        let value = unsafe { value.Anonymous.largeValue };
        (value >= 0).then_some(value as u64)
    })
}
fn percent_counter_array(counter: usize) -> (Vec<(String, f64)>, bool) {
    let mut complete = false;
    let values = formatted_counter_array(counter, PDH_FMT_DOUBLE, Some(&mut complete), |value| {
        let value = unsafe { value.Anonymous.doubleValue };
        (value.is_finite() && value >= 0.0).then_some(value)
    });
    (values, complete)
}
fn formatted_counter_array<T>(
    counter: usize,
    format: u32,
    mut complete: Option<&mut bool>,
    read: impl Fn(&PDH_FMT_COUNTERVALUE) -> Option<T>,
) -> Vec<(String, T)> {
    if counter == 0 {
        return vec![];
    }
    let mut bytes = 0;
    let mut count = 0;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter as _,
            format,
            &mut bytes,
            &mut count,
            ptr::null_mut(),
        )
    };
    if status != PDH_MORE_DATA || bytes == 0 || bytes > 16 * 1024 * 1024 {
        return vec![];
    }
    // u64 storage gives PDH_FMT_COUNTERVALUE_ITEM_W the alignment required on
    // x64, rather than casting an arbitrarily aligned Vec<u8>.
    let mut storage = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
    let pointer = storage.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    if unsafe {
        PdhGetFormattedCounterArrayW(counter as _, format, &mut bytes, &mut count, pointer)
    } != 0
    {
        return vec![];
    }
    if (count as usize).saturating_mul(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())
        > storage.len() * size_of::<u64>()
    {
        return vec![];
    }
    let start = storage.as_ptr() as usize;
    let end = start + storage.len() * size_of::<u64>();
    if let Some(complete) = complete.as_deref_mut() { *complete = true; }
    let mut result = vec![];
    for item in unsafe { std::slice::from_raw_parts(pointer, count as usize) } {
        if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
            && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
        {
            if let Some(complete) = complete.as_deref_mut() { *complete = false; }
            continue;
        }
        let Some(value) = read(&item.FmtValue) else {
            if let Some(complete) = complete.as_deref_mut() { *complete = false; }
            continue;
        };
        let address = item.szName as usize;
        if address < start || address >= end || !address.is_multiple_of(2) {
            if let Some(complete) = complete.as_deref_mut() { *complete = false; }
            continue;
        }
        let maximum = (end - address) / size_of::<u16>();
        let name = unsafe { std::slice::from_raw_parts(item.szName, maximum) };
        let Some(length) = name.iter().position(|c| *c == 0) else {
            if let Some(complete) = complete.as_deref_mut() { *complete = false; }
            continue;
        };
        result.push((
            String::from_utf16_lossy(&name[..length]).to_ascii_lowercase(),
            value,
        ));
    }
    // Avoid double-counting an instance if a performance provider repeats it.
    let unique: HashMap<String, T> = result.into_iter().collect();
    unique.into_iter().collect()
}

fn instance_luid(instance: &str) -> Option<String> {
    let start = instance.find("luid_0x")?;
    let end = instance[start..].find("_phys_").map(|n| start + n)?;
    Some(instance[start..end].to_string())
}
fn instance_pid(instance: &str) -> Option<u32> {
    instance
        .strip_prefix("pid_")?
        .split('_')
        .next()?
        .parse()
        .ok()
}

fn with_sampler<T>(read: impl FnOnce(&Sampler) -> T) -> Option<T> {
    static SAMPLER: OnceLock<Mutex<Sampler>> = OnceLock::new();
    let mut sampler = SAMPLER
        .get_or_init(|| Mutex::new(Sampler::new()))
        .lock()
        .ok()?;
    sampler.refresh();
    Some(read(&sampler))
}
pub fn sample() -> Vec<GpuMemorySnapshot> {
    with_sampler(|s| s.gpus.clone()).unwrap_or_default()
}
pub fn sample_for_tree(tree: &HashSet<u32>) -> Vec<GpuMemorySnapshot> {
    with_sampler(|s| {
        s.gpus
            .iter()
            .filter(|gpu| {
                s.owned_instances
                    .iter()
                    .any(|(id, pid)| id == &gpu.id && tree.contains(pid))
            })
            .cloned()
            .collect()
    })
    .unwrap_or_default()
}

pub fn sample_process_usage(tree: &HashSet<u32>) -> HashMap<String, ProcessGpuUsage> {
    with_sampler(|s| s.gpus.iter().map(|gpu| {
        let utilization_percent = s.engines_complete.then(|| windows_owned_engine_utilization(&gpu.id, &s.engines, tree)).flatten();
        (gpu.id.clone(), ProcessGpuUsage {
            utilization_percent,
            // GPU Process Memory includes allocations shared across processes.
            // PDH does not identify those buffers: summing the process charges
            // would falsely present them as disjoint physical VRAM usage.
            memory_bytes: None,
            memory_accounting: None,
        })
    }).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counter_instance_identity_does_not_confuse_pid_or_linked_nodes() {
        let name = "pid_4212_luid_0x00000000_0x0000a527_phys_0";
        assert_eq!(instance_pid(name), Some(4212));
        assert_eq!(
            instance_luid(name).as_deref(),
            Some("luid_0x00000000_0x0000a527")
        );
        assert_eq!(instance_pid("luid_0x00000000_0x0000a527_phys_0"), None);
        assert_eq!(instance_luid("pid_4212_others"), None);
    }
}
