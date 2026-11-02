//! Read-only Intel Level Zero Sysman telemetry. The installed loader/driver is
//! optional; unsupported functions and denied telemetry remain unknown.
use super::{Library, Reading};
use crate::gpu_memory::MemoryKind;
use std::{
    collections::HashMap,
    ffi::{c_char, c_void},
    mem::zeroed,
    ptr,
};
#[cfg(test)]
use std::mem::size_of;
type Handle = *mut c_void;
type Init = unsafe extern "C" fn(u32) -> u32;
type Drivers = unsafe extern "C" fn(*mut u32, *mut Handle) -> u32;
type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> u32;
type Pci = unsafe extern "C" fn(Handle, *mut PciProperties) -> u32;
type Properties = unsafe extern "C" fn(Handle, *mut DeviceProperties) -> u32;
type CardPower = unsafe extern "C" fn(Handle, *mut Handle) -> u32;
type Energy = unsafe extern "C" fn(Handle, *mut Counter) -> u32;
type EnginePropertiesFn = unsafe extern "C" fn(Handle, *mut EngineProperties) -> u32;
type TempPropertiesFn = unsafe extern "C" fn(Handle, *mut TempProperties) -> u32;
type Temperature = unsafe extern "C" fn(Handle, *mut f64) -> u32;
type MemPropertiesFn = unsafe extern "C" fn(Handle, *mut MemProperties) -> u32;
type MemStateFn = unsafe extern "C" fn(Handle, *mut MemState) -> u32;
#[repr(C)]
struct PciProperties {
    stype: u32,
    next: *mut c_void,
    address: [u32; 4],
    generation: i32,
    width: i32,
    max_bandwidth: i64,
    have_counters: [u8; 3],
}
#[repr(C)]
struct CoreProperties {
    stype: u32,
    next: *mut c_void,
    kind: u32,
    vendor: u32,
    device: u32,
    flags: u32,
    subdevice: u32,
    clock: u32,
    max_alloc: u64,
    counts: [u32; 7],
    timer: u64,
    timestamp_bits: [u32; 2],
    uuid: [u8; 16],
    name: [c_char; 256],
}
#[repr(C)]
struct DeviceProperties {
    stype: u32,
    next: *mut c_void,
    core: CoreProperties,
    subdevices: u32,
    strings: [[c_char; 64]; 6],
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Counter {
    value: u64,
    timestamp: u64,
}
#[repr(C)]
struct EngineProperties {
    stype: u32,
    next: *mut c_void,
    kind: u32,
    on_subdevice: u8,
    subdevice: u32,
}
#[repr(C)]
struct TempProperties {
    stype: u32,
    next: *mut c_void,
    kind: u32,
    on_subdevice: u8,
    subdevice: u32,
    max: f64,
    supported: [u8; 3],
}
#[repr(C)]
struct MemProperties {
    stype: u32,
    next: *mut c_void,
    kind: u32,
    on_subdevice: u8,
    subdevice: u32,
    location: u32,
    physical_size: u64,
    bus_width: i32,
    channels: i32,
}
#[repr(C)]
struct MemState {
    stype: u32,
    next: *const c_void,
    health: u32,
    free: u64,
    size: u64,
}
fn handles(mut call: impl FnMut(*mut u32, *mut Handle) -> u32) -> Vec<usize> {
    let mut count = 0;
    if call(&mut count, ptr::null_mut()) != 0 || count == 0 || count > 128 {
        return vec![];
    }
    let mut values = vec![ptr::null_mut(); count as usize];
    if call(&mut count, values.as_mut_ptr()) != 0 || count as usize > values.len() {
        return vec![];
    }
    values
        .into_iter()
        .take(count as usize)
        .filter(|p| !p.is_null())
        .map(|p| p as usize)
        .collect()
}
fn delta(previous: Counter, current: Counter) -> Option<f64> {
    let elapsed = current.timestamp.checked_sub(previous.timestamp)?;
    let value = current.value.checked_sub(previous.value)?;
    (elapsed > 0).then(|| value as f64 / elapsed as f64)
}
pub(super) struct Intel {
    _library: Library,
    drivers: Drivers,
    devices: Enumerate,
    pci: Pci,
    properties: Properties,
    card_power: Option<CardPower>,
    energy: Option<Energy>,
    engines: Option<Enumerate>,
    engine_properties: Option<EnginePropertiesFn>,
    activity: Option<Energy>,
    temperatures: Option<Enumerate>,
    temp_properties: Option<TempPropertiesFn>,
    temperature: Option<Temperature>,
    memories: Option<Enumerate>,
    mem_properties: Option<MemPropertiesFn>,
    mem_state: Option<MemStateFn>,
    previous: HashMap<(String, usize, bool), Counter>,
}
impl Intel {
    pub(super) fn new() -> Option<Self> {
        let library = Library::new(c"libze_loader.so.1")?;
        unsafe {
            let init: Init = library.symbol(c"zesInit")?;
            let drivers = library.symbol(c"zesDriverGet")?;
            let devices = library.symbol(c"zesDeviceGet")?;
            let pci = library.symbol(c"zesDevicePciGetProperties")?;
            let properties = library.symbol(c"zesDeviceGetProperties")?;
            let card_power = library.symbol(c"zesDeviceGetCardPowerDomain");
            let energy = library.symbol(c"zesPowerGetEnergyCounter");
            let engines = library.symbol(c"zesDeviceEnumEngineGroups");
            let engine_properties = library.symbol(c"zesEngineGetProperties");
            let activity = library.symbol(c"zesEngineGetActivity");
            let temperatures = library.symbol(c"zesDeviceEnumTemperatureSensors");
            let temp_properties = library.symbol(c"zesTemperatureGetProperties");
            let temperature = library.symbol(c"zesTemperatureGetState");
            let memories = library.symbol(c"zesDeviceEnumMemoryModules");
            let mem_properties = library.symbol(c"zesMemoryGetProperties");
            let mem_state = library.symbol(c"zesMemoryGetState");
            if init(0) != 0 {
                return None;
            }
            Some(Self {
                _library: library,
                drivers,
                devices,
                pci,
                properties,
                card_power,
                energy,
                engines,
                engine_properties,
                activity,
                temperatures,
                temp_properties,
                temperature,
                memories,
                mem_properties,
                mem_state,
                previous: HashMap::new(),
            })
        }
    }
    pub(super) fn sample(&mut self) -> Vec<Reading> {
        let mut output = vec![];
        let mut current_counters = HashMap::new();
        unsafe {
            for driver in handles(|count, values| (self.drivers)(count, values)) {
                for device in handles(|count, values| (self.devices)(driver as _, count, values)) {
                    let mut pci: PciProperties = zeroed();
                    pci.stype = 2;
                    if (self.pci)(device as _, &mut pci) != 0
                        || pci.address[0] > 0xffff
                        || pci.address[1] > 255
                        || pci.address[2] > 31
                        || pci.address[3] > 7
                    {
                        continue;
                    }
                    let pci = format!(
                        "{:04x}:{:02x}:{:02x}.{}",
                        pci.address[0], pci.address[1], pci.address[2], pci.address[3]
                    );
                    let mut properties: DeviceProperties = zeroed();
                    properties.stype = 1;
                    properties.core.stype = 3;
                    let valid = (self.properties)(device as _, &mut properties) == 0
                        && properties.core.vendor == 0x8086
                        && properties.core.kind == 1;
                    if !valid {
                        continue;
                    }
                    let kind = valid.then_some(if properties.core.flags & 1 != 0 {
                        MemoryKind::Unified
                    } else {
                        MemoryKind::Dedicated
                    });
                    let name = valid
                        .then(|| super::c_string(&properties.core.name))
                        .flatten();
                    let mut reading = Reading {
                        vendor: 0x8086,
                        pci: pci.clone(),
                        name,
                        kind,
                        ..Default::default()
                    };
                    if let (Some(domain), Some(energy)) = (self.card_power, self.energy) {
                        let mut power = ptr::null_mut();
                        let mut counter: Counter = zeroed();
                        if domain(device as _, &mut power) == 0
                            && !power.is_null()
                            && energy(power, &mut counter) == 0
                        {
                            let key = (pci.clone(), power as usize, true);
                            reading.watts = self
                                .previous
                                .get(&key)
                                .copied()
                                .and_then(|previous| delta(previous, counter));
                            current_counters.insert(key, counter);
                        }
                    }
                    if let (Some(enumerate), Some(properties), Some(activity)) =
                        (self.engines, self.engine_properties, self.activity)
                    {
                        let mut groups = vec![];
                        for engine in handles(|count, values| enumerate(device as _, count, values))
                        {
                            let mut props: EngineProperties = zeroed();
                            props.stype = 5;
                            if properties(engine as _, &mut props) == 0 && props.on_subdevice == 0 {
                                groups.push((engine, props.kind));
                            }
                        }
                        let all = groups.iter().any(|(_, kind)| *kind == 0);
                        for (engine, kind) in groups {
                            if all && kind != 0 {
                                continue;
                            }
                            let mut counter: Counter = zeroed();
                            if activity(engine as _, &mut counter) != 0 {
                                continue;
                            }
                            let key = (pci.clone(), engine, false);
                            let utilization = self
                                .previous
                                .get(&key)
                                .copied()
                                .and_then(|previous| delta(previous, counter))
                                .map(|ratio| (ratio * 100.0).clamp(0.0, 100.0));
                            current_counters.insert(key, counter);
                            reading.utilization = reading
                                .utilization
                                .into_iter()
                                .chain(utilization)
                                .reduce(f64::max);
                        }
                    }
                    if let (Some(enumerate), Some(properties), Some(temperature)) =
                        (self.temperatures, self.temp_properties, self.temperature)
                    {
                        for sensor in handles(|count, values| enumerate(device as _, count, values))
                        {
                            let mut props: TempProperties = zeroed();
                            props.stype = 0x14;
                            let mut value = 0.0;
                            if properties(sensor as _, &mut props) == 0
                                && props.kind == 1
                                && temperature(sensor as _, &mut value) == 0
                                && value.is_finite()
                                && (0.0..=200.0).contains(&value)
                            {
                                reading.temperature = reading
                                    .temperature
                                    .into_iter()
                                    .chain(Some(value))
                                    .reduce(f64::max);
                            }
                        }
                    }
                    if kind == Some(MemoryKind::Dedicated) {
                        if let (Some(enumerate), Some(properties), Some(state)) =
                            (self.memories, self.mem_properties, self.mem_state)
                        {
                            let mut modules = vec![];
                            for memory in
                                handles(|count, values| enumerate(device as _, count, values))
                            {
                                let mut props: MemProperties = zeroed();
                                props.stype = 0xb;
                                let mut value: MemState = zeroed();
                                value.stype = 0x1e;
                                if properties(memory as _, &mut props) == 0
                                    && props.location == 1
                                    && state(memory as _, &mut value) == 0
                                    && value.size > 0
                                    && value.size != u64::MAX
                                    && value.free <= value.size
                                {
                                    modules.push((props.on_subdevice, value.size, value.free));
                                }
                            }
                            let root = modules.iter().any(|(sub, _, _)| *sub == 0);
                            let selected: Vec<_> = modules
                                .into_iter()
                                .filter(|(sub, _, _)| !root || *sub == 0)
                                .collect();
                            if !selected.is_empty() {
                                let total = selected
                                    .iter()
                                    .try_fold(0u64, |sum, (_, total, _)| sum.checked_add(*total));
                                let free = selected
                                    .iter()
                                    .try_fold(0u64, |sum, (_, _, free)| sum.checked_add(*free));
                                reading.total = total;
                                reading.used = total
                                    .zip(free)
                                    .and_then(|(total, free)| total.checked_sub(free));
                            }
                        }
                    }
                    output.push(reading);
                }
            }
        }
        self.previous = current_counters;
        output
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sysman_counter_units_resets_and_struct_layouts() {
        assert_eq!(size_of::<PciProperties>(), 56);
        assert_eq!(size_of::<CoreProperties>(), 368);
        assert_eq!(size_of::<DeviceProperties>(), 776);
        assert_eq!(size_of::<TempProperties>(), 48);
        assert_eq!(size_of::<MemProperties>(), 48);
        assert_eq!(size_of::<MemState>(), 40);
        assert_eq!(
            delta(
                Counter {
                    value: 1_000_000,
                    timestamp: 1_000_000
                },
                Counter {
                    value: 3_000_000,
                    timestamp: 2_000_000
                }
            ),
            Some(2.0)
        );
        assert_eq!(
            delta(
                Counter {
                    value: 2,
                    timestamp: 2
                },
                Counter {
                    value: 1,
                    timestamp: 3
                }
            ),
            None
        );
        assert_eq!(
            delta(
                Counter {
                    value: 1,
                    timestamp: 2
                },
                Counter {
                    value: 1,
                    timestamp: 3
                }
            ),
            Some(0.0)
        );
        assert_eq!(
            delta(
                Counter {
                    value: 1,
                    timestamp: 2
                },
                Counter {
                    value: 2,
                    timestamp: 2
                }
            ),
            None
        );
    }
}
