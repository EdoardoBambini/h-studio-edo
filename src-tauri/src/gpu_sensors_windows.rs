//! Optional, read-only vendor sensors. Drivers provide these DLLs; the app never
//! downloads an SDK, elevates privileges, or substitutes a power cap for watts.
use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr},
    mem::{size_of, size_of_val, zeroed},
    path::{Path, PathBuf},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::Graphics::Direct3D::{
        D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
        D3DKMT_ADAPTERADDRESS, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID,
        D3DKMT_QUERYADAPTERINFO, KMTQAITYPE_ADAPTERADDRESS,
    },
    Win32::{
        Foundation::{FreeLibrary, LUID},
        System::Com::CoTaskMemFree,
        System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
        UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath},
    },
};

#[path = "gpu_intel_windows.rs"]
mod intel;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PciAddress {
    pub(super) bus: u32,
    pub(super) device: u32,
    pub(super) function: u32,
}

pub(super) fn pci_address(low: u32, high: i32) -> Option<PciAddress> {
    unsafe {
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: LUID {
                LowPart: low,
                HighPart: high,
            },
            ..zeroed()
        };
        if D3DKMTOpenAdapterFromLuid(&mut open) < 0 {
            return None;
        }
        let mut address: D3DKMT_ADAPTERADDRESS = zeroed();
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERADDRESS,
            pPrivateDriverData: (&mut address as *mut D3DKMT_ADAPTERADDRESS).cast(),
            PrivateDriverDataSize: size_of::<D3DKMT_ADAPTERADDRESS>() as u32,
        };
        let status = D3DKMTQueryAdapterInfo(&mut query);
        D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        (status >= 0
            && address.BusNumber <= 255
            && address.DeviceNumber <= 31
            && address.FunctionNumber <= 7)
            .then_some(PciAddress {
                bus: address.BusNumber,
                device: address.DeviceNumber,
                function: address.FunctionNumber,
            })
    }
}

fn program_files() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    unsafe {
        let mut pointer = ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, ptr::null_mut(), &mut pointer) < 0
            || pointer.is_null()
        {
            return None;
        }
        let mut length = 0;
        while *pointer.add(length) != 0 {
            length += 1;
        }
        let result = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
            pointer, length,
        )));
        CoTaskMemFree(pointer.cast());
        Some(result)
    }
}

struct Library(usize);
impl Library {
    fn system(name: &str) -> Option<Self> {
        let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        let handle =
            unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        (!handle.is_null()).then(|| Self(handle as usize))
    }
    fn installed(path: &Path) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        if !path.is_absolute() {
            return None;
        }
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let handle = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        (!handle.is_null()).then(|| Self(handle as usize))
    }
    // Only fixed, documented function pointer types are requested below.
    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Option<T> {
        let address = unsafe { GetProcAddress(self.0 as _, name.as_ptr().cast()) }?;
        assert_eq!(size_of::<T>(), size_of_val(&address));
        Some(unsafe { std::mem::transmute_copy(&address) })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0 as _);
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Reading {
    pub power_watts: Option<f64>,
    pub temperature_celsius: Option<f64>,
}

pub(super) struct Reader {
    nvml: Option<Nvml>,
    amd: Option<Amd>,
    intel: Option<intel::Intel>,
    sampled_at: Option<Instant>,
    readings: HashMap<PciAddress, Reading>,
}
impl Reader {
    pub(super) fn new() -> Self {
        Self {
            nvml: Nvml::new(),
            amd: Amd::new(),
            intel: intel::Intel::new(),
            sampled_at: None,
            readings: HashMap::new(),
        }
    }
    pub(super) fn refresh(&mut self, adapters: impl Iterator<Item = (u32, Option<PciAddress>)>) {
        if self
            .sampled_at
            .is_some_and(|last| last.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.sampled_at = Some(Instant::now());
        self.readings.clear();
        let adapters: Vec<_> = adapters
            .filter_map(|(vendor, pci)| Some((vendor, pci?)))
            .collect();
        if adapters.iter().any(|(vendor, _)| *vendor == 0x10de) {
            if let Some(nvml) = &self.nvml {
                self.readings.extend(nvml.sample());
            }
        }
        if adapters.iter().any(|(vendor, _)| *vendor == 0x1002) {
            if let Some(amd) = &self.amd {
                self.readings.extend(amd.sample());
            }
        }
        if adapters.iter().any(|(vendor, _)| *vendor == 0x8086) {
            if let Some(intel) = &mut self.intel {
                self.readings.extend(intel.sample());
            }
        }
    }
    pub(super) fn get(&self, address: PciAddress) -> Option<Reading> {
        self.readings.get(&address).copied()
    }
}

type NvmlInit = unsafe extern "C" fn() -> i32;
type NvmlShutdown = unsafe extern "C" fn() -> i32;
type NvmlCount = unsafe extern "C" fn(*mut u32) -> i32;
type NvmlHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type NvmlPci = unsafe extern "C" fn(*mut c_void, *mut NvmlPciInfo) -> i32;
type NvmlPower = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type NvmlTemperature = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
#[repr(C)]
struct NvmlPciInfo {
    bus_id_legacy: [c_char; 16],
    domain: u32,
    bus: u32,
    device: u32,
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [c_char; 32],
}
struct Nvml {
    _library: Library,
    shutdown: NvmlShutdown,
    count: NvmlCount,
    handle: NvmlHandle,
    pci: NvmlPci,
    power: Option<NvmlPower>,
    temperature: Option<NvmlTemperature>,
}
impl Nvml {
    fn new() -> Option<Self> {
        // New drivers use System32; some older packages use the installed NVSMI
        // directory. Never search the working directory or the user's PATH.
        let library = Library::system("nvml.dll").or_else(|| {
            let folder = program_files()?;
            Library::installed(&folder.join("NVIDIA Corporation/NVSMI/nvml.dll"))
        })?;
        unsafe {
            let init: NvmlInit = library.symbol(c"nvmlInit_v2")?;
            let shutdown = library.symbol(c"nvmlShutdown")?;
            let count = library.symbol(c"nvmlDeviceGetCount_v2")?;
            let handle = library.symbol(c"nvmlDeviceGetHandleByIndex_v2")?;
            let pci = library.symbol(c"nvmlDeviceGetPciInfo_v3")?;
            let power = library.symbol(c"nvmlDeviceGetPowerUsage");
            let temperature = library.symbol(c"nvmlDeviceGetTemperature");
            if init() != 0 {
                return None;
            }
            Some(Self {
                _library: library,
                shutdown,
                count,
                handle,
                pci,
                power,
                temperature,
            })
        }
    }
    fn sample(&self) -> HashMap<PciAddress, Reading> {
        let mut result = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        unsafe {
            let mut count = 0;
            if (self.count)(&mut count) != 0 || count > 128 {
                return result;
            }
            for index in 0..count {
                let mut device = ptr::null_mut();
                let mut pci: NvmlPciInfo = zeroed();
                if (self.handle)(index, &mut device) != 0
                    || device.is_null()
                    || (self.pci)(device, &mut pci) != 0
                {
                    continue;
                }
                // DXGI's adapter address has no PCI-domain field. Reject any
                // colliding bus/device/function identities instead of guessing.
                let function = pci
                    .bus_id
                    .iter()
                    .position(|v| *v == 0)
                    .and_then(|length| {
                        std::str::from_utf8(std::slice::from_raw_parts(
                            pci.bus_id.as_ptr().cast::<u8>(),
                            length,
                        ))
                        .ok()
                    })
                    .and_then(|id| id.rsplit_once('.'))
                    .and_then(|(_, function)| u32::from_str_radix(function, 16).ok());
                let Some(function) = function else {
                    continue;
                };
                if pci.bus > 255 || pci.device > 31 || function > 7 {
                    continue;
                }
                let address = PciAddress {
                    bus: pci.bus,
                    device: pci.device,
                    function,
                };
                if !seen.insert(address) {
                    result.remove(&address);
                    continue;
                }
                let mut power = 0;
                let mut temperature = 0;
                result.insert(
                    address,
                    Reading {
                        power_watts: self
                            .power
                            .filter(|get| get(device, &mut power) == 0)
                            .map(|_| f64::from(power) / 1000.0),
                        temperature_celsius: self
                            .temperature
                            .filter(|get| get(device, 0, &mut temperature) == 0)
                            .and_then(|_| (temperature <= 200).then_some(f64::from(temperature))),
                    },
                );
            }
        }
        result
    }
}
impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}

type AdlCreate =
    unsafe extern "C" fn(unsafe extern "C" fn(i32) -> *mut c_void, i32, *mut *mut c_void) -> i32;
type AdlDestroy = unsafe extern "C" fn(*mut c_void) -> i32;
type AdlCount = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type AdlInfo = unsafe extern "C" fn(*mut c_void, *mut AmdAdapterInfo, i32) -> i32;
type AdlPower = unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32) -> i32;
type AdlTemperature = unsafe extern "C" fn(*mut c_void, i32, *mut i32) -> i32;
type AdlPmLog = unsafe extern "C" fn(*mut c_void, i32, *mut AmdPmLog) -> i32;

#[derive(Clone, Copy)]
#[repr(C)]
struct AmdSensor {
    supported: i32,
    value: i32,
}
#[repr(C)]
struct AmdPmLog {
    size: i32,
    sensors: [AmdSensor; 256],
}
impl AmdPmLog {
    fn reading(&self) -> Reading {
        // Official ADL_PMLOG_SENSORS IDs. Watts/edge °C are already scaled,
        // unlike Overdrive6's fixed-point watts/millidegrees. Only supported
        // consumption sensors qualify: power-limit and partial rails do not.
        let sensor = |index: usize| {
            let sensor = self.sensors[index];
            (sensor.supported != 0 && sensor.value >= 0).then_some(f64::from(sensor.value))
        };
        Reading {
            power_watts: sensor(73).or_else(|| sensor(23)), // board, then ASIC
            temperature_celsius: sensor(8).filter(|degrees| *degrees <= 200.0),
        }
    }
}
#[repr(C)]
struct AmdAdapterInfo {
    size: i32,
    index: i32,
    udid: [c_char; 256],
    bus: i32,
    device: i32,
    function: i32,
    vendor: i32,
    name: [c_char; 256],
    display_name: [c_char; 256],
    present: i32,
    exist: i32,
    driver_path: [c_char; 256],
    driver_path_ext: [c_char; 256],
    pnp: [c_char; 256],
    display_index: i32,
}
struct Amd {
    _library: Library,
    context: usize,
    destroy: AdlDestroy,
    count: AdlCount,
    info: AdlInfo,
    power: Option<AdlPower>,
    temperature: Option<AdlTemperature>,
    pm_log: Option<AdlPmLog>,
}
unsafe extern "C" fn adl_allocate(bytes: i32) -> *mut c_void {
    if bytes <= 0 {
        return ptr::null_mut();
    }
    unsafe { libc::malloc(bytes as usize) }
}
impl Amd {
    fn new() -> Option<Self> {
        let library = Library::system("atiadlxx.dll")?;
        unsafe {
            let create: AdlCreate = library.symbol(c"ADL2_Main_Control_Create")?;
            let destroy = library.symbol(c"ADL2_Main_Control_Destroy")?;
            let count = library.symbol(c"ADL2_Adapter_NumberOfAdapters_Get")?;
            let info = library.symbol(c"ADL2_Adapter_AdapterInfo_Get")?;
            let power = library.symbol(c"ADL2_Overdrive6_CurrentPower_Get");
            let pm_log = library.symbol(c"ADL2_New_QueryPMLogData_Get");
            let temperature = library.symbol(c"ADL2_Overdrive6_Temperature_Get");
            let mut context = ptr::null_mut();
            if create(adl_allocate, 1, &mut context) != 0 || context.is_null() {
                return None;
            }
            Some(Self {
                _library: library,
                context: context as usize,
                destroy,
                count,
                info,
                power,
                temperature,
                pm_log,
            })
        }
    }
    fn sample(&self) -> HashMap<PciAddress, Reading> {
        let mut result = HashMap::new();
        unsafe {
            let mut count = 0;
            if (self.count)(self.context as _, &mut count) != 0 || !(1..=128).contains(&count) {
                return result;
            }
            let mut adapters: Vec<AmdAdapterInfo> = (0..count)
                .map(|_| {
                    let mut info: AmdAdapterInfo = zeroed();
                    info.size = size_of::<AmdAdapterInfo>() as i32;
                    info
                })
                .collect();
            if (self.info)(
                self.context as _,
                adapters.as_mut_ptr(),
                (adapters.len() * size_of::<AmdAdapterInfo>()) as i32,
            ) != 0
            {
                return result;
            }
            for adapter in adapters {
                if adapter.exist == 0
                    || !(0..=255).contains(&adapter.bus)
                    || !(0..=31).contains(&adapter.device)
                    || !(0..=7).contains(&adapter.function)
                {
                    continue;
                }
                let address = PciAddress {
                    bus: adapter.bus as u32,
                    device: adapter.device as u32,
                    function: adapter.function as u32,
                };
                if result.contains_key(&address) {
                    continue;
                } // ADL can repeat a GPU per output.
                let mut power = 0;
                let mut temperature = 0;
                // PMLog covers newer Radeon generations. It is a bounded
                // read-only query (at most once every two seconds), without
                // creating a persistent driver logging session.
                let mut metrics: AmdPmLog = zeroed();
                metrics.size = size_of::<AmdPmLog>() as i32;
                let metrics = self
                    .pm_log
                    .filter(|get| get(self.context as _, adapter.index, &mut metrics) == 0)
                    .map(|_| metrics.reading())
                    .unwrap_or_default();
                let watts = metrics.power_watts.or_else(|| {
                    self.power
                        .filter(|get| get(self.context as _, adapter.index, 0, &mut power) == 0)
                        .and_then(|_| (power >= 0).then_some(f64::from(power) / 256.0))
                });
                let degrees = metrics.temperature_celsius.or_else(|| {
                    self.temperature
                        .filter(|get| get(self.context as _, adapter.index, &mut temperature) == 0)
                        .and_then(|_| {
                            (0..=200_000)
                                .contains(&temperature)
                                .then_some(f64::from(temperature) / 1000.0)
                        })
                });
                // Board/ASIC consumption from supported sensors; never a
                // configured limit or a percentage of the board's rating.
                result.insert(
                    address,
                    Reading {
                        power_watts: watts,
                        temperature_celsius: degrees,
                    },
                );
            }
        }
        result
    }
}
impl Drop for Amd {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.context as _);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn amd_pmlog_prefers_supported_board_power_and_preserves_units() {
        let mut log: AmdPmLog = unsafe { zeroed() };
        log.sensors[23] = AmdSensor {
            supported: 1,
            value: 240,
        };
        log.sensors[73] = AmdSensor {
            supported: 0,
            value: 999,
        };
        log.sensors[8] = AmdSensor {
            supported: 1,
            value: 63,
        };
        log.sensors[47] = AmdSensor {
            supported: 1,
            value: 355,
        }; // Power limit, never consumed.
        assert_eq!(log.reading().power_watts, Some(240.0));
        assert_eq!(log.reading().temperature_celsius, Some(63.0));
        log.sensors[73] = AmdSensor {
            supported: 1,
            value: 305,
        };
        assert_eq!(log.reading().power_watts, Some(305.0));
        log.sensors[73].value = -1;
        assert_eq!(log.reading().power_watts, Some(240.0));
        log.sensors[23].supported = 0;
        assert_eq!(log.reading().power_watts, None);
        log.sensors[73].value = 0;
        assert_eq!(log.reading().power_watts, Some(0.0));
    }
    #[test]
    fn documented_vendor_struct_layouts_are_preserved() {
        assert_eq!(size_of::<NvmlPciInfo>(), 68);
        assert_eq!(size_of::<AmdAdapterInfo>(), 1572);
        assert_eq!(size_of::<AmdPmLog>(), 2052);
    }
}
