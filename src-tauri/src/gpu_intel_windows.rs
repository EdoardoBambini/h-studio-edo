//! Optional read-only Intel Graphics Control Library telemetry, from the driver.
//! Official IGCL units/support flags are required; limits and power percentages
//! are never used as consumption. No overclock/control API is resolved.
use super::{Library, PciAddress, Reading};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr,
};
type Handle = *mut c_void;
type Init = unsafe extern "C" fn(*mut InitArgs, *mut Handle) -> u32;
type Close = unsafe extern "C" fn(Handle) -> u32;
type Devices = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> u32;
type Pci = unsafe extern "C" fn(Handle, *mut PciProperties) -> u32;
type Telemetry = unsafe extern "C" fn(Handle, *mut PowerTelemetry) -> u32;
#[repr(C)]
struct InitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    application_id: [u8; 16],
}
#[repr(C)]
struct PciAddressRaw {
    size: u32,
    version: u8,
    domain: u32,
    bus: u32,
    device: u32,
    function: u32,
}
#[repr(C)]
struct PciSpeed {
    size: u32,
    version: u8,
    generation: i32,
    width: i32,
    max_bandwidth: i64,
}
#[repr(C)]
struct PciProperties {
    size: u32,
    version: u8,
    address: PciAddressRaw,
    max_speed: PciSpeed,
    bar_supported: u8,
    bar_enabled: u8,
}
#[derive(Clone, Copy)]
#[repr(C)]
struct Item {
    supported: u8,
    units: u32,
    kind: u32,
    bits: u64,
}
impl Item {
    fn double(&self, units: u32) -> Option<f64> {
        let value = f64::from_bits(self.bits);
        (self.supported != 0
            && self.units == units
            && self.kind == 9
            && value.is_finite()
            && value >= 0.0)
            .then_some(value)
    }
}
#[repr(C)]
struct Psu {
    supported: u8,
    kind: u32,
    energy: Item,
    voltage: Item,
}
#[repr(C)]
struct PowerTelemetry {
    size: u32,
    version: u8,
    timestamp: Item,
    gpu_energy: Item,
    gpu_voltage: Item,
    gpu_clock: Item,
    gpu_temperature: Item,
    global_activity: Item,
    render_activity: Item,
    media_activity: Item,
    gpu_limited: [u8; 5],
    vram_energy: Item,
    vram_voltage: Item,
    vram_clock: Item,
    vram_effective: Item,
    vram_read: Item,
    vram_write: Item,
    vram_temperature: Item,
    vram_limited: [u8; 5],
    card_energy: Item,
    psu: [Psu; 5],
    fan: [Item; 5],
    extended: [Item; 9],
}
#[derive(Clone, Copy)]
struct Energy {
    board: bool,
    joules: f64,
    seconds: f64,
}
fn power(previous: Energy, current: Energy) -> Option<f64> {
    if previous.board != current.board
        || current.seconds <= previous.seconds
        || current.joules < previous.joules
    {
        return None;
    }
    let watts = (current.joules - previous.joules) / (current.seconds - previous.seconds);
    (watts.is_finite() && watts >= 0.0).then_some(watts)
}
pub(super) struct Intel {
    _library: Library,
    context: usize,
    close: Close,
    devices: Devices,
    pci: Pci,
    telemetry: Telemetry,
    previous: HashMap<PciAddress, Energy>,
}
impl Intel {
    pub(super) fn new() -> Option<Self> {
        let library = Library::system("ControlLib.dll")?;
        unsafe {
            let init: Init = library.symbol(c"ctlInit")?;
            let close = library.symbol(c"ctlClose")?;
            let devices = library.symbol(c"ctlEnumerateDevices")?;
            let pci = library.symbol(c"ctlPciGetProperties")?;
            let telemetry = library.symbol(c"ctlPowerTelemetryGet")?;
            let mut args: InitArgs = zeroed();
            args.size = size_of::<InitArgs>() as u32;
            args.app_version = 1 << 16;
            args.flags = 1; // API 1.0 and the telemetry backend.
            let mut context = ptr::null_mut();
            if init(&mut args, &mut context) != 0 || context.is_null() {
                return None;
            }
            Some(Self {
                _library: library,
                context: context as usize,
                close,
                devices,
                pci,
                telemetry,
                previous: HashMap::new(),
            })
        }
    }
    pub(super) fn sample(&mut self) -> HashMap<PciAddress, Reading> {
        let mut output = HashMap::new();
        let mut seen = HashSet::new();
        unsafe {
            let mut count = 0;
            if (self.devices)(self.context as _, &mut count, ptr::null_mut()) != 0
                || count == 0
                || count > 128
            {
                self.previous.clear();
                return output;
            }
            let mut devices = vec![ptr::null_mut(); count as usize];
            if (self.devices)(self.context as _, &mut count, devices.as_mut_ptr()) != 0
                || count as usize > devices.len()
            {
                self.previous.clear();
                return output;
            }
            for device in devices
                .into_iter()
                .take(count as usize)
                .filter(|d| !d.is_null())
            {
                let mut pci: PciProperties = zeroed();
                pci.size = size_of::<PciProperties>() as u32;
                pci.address.size = size_of::<PciAddressRaw>() as u32;
                pci.max_speed.size = size_of::<PciSpeed>() as u32;
                if (self.pci)(device, &mut pci) != 0
                    || pci.address.bus > 255
                    || pci.address.device > 31
                    || pci.address.function > 7
                {
                    continue;
                }
                let address = PciAddress {
                    bus: pci.address.bus,
                    device: pci.address.device,
                    function: pci.address.function,
                };
                // Windows' DXGI PCI address lacks a domain. Ambiguous identities
                // do not qualify, even if the underlying Intel API distinguishes them.
                if !seen.insert(address) {
                    output.remove(&address);
                    self.previous.remove(&address);
                    continue;
                }
                let mut sample: PowerTelemetry = zeroed();
                sample.size = size_of::<PowerTelemetry>() as u32;
                if (self.telemetry)(device, &mut sample) != 0 {
                    self.previous.remove(&address);
                    continue;
                }
                let energy = sample.timestamp.double(7).and_then(|seconds| {
                    sample
                        .card_energy
                        .double(6)
                        .map(|joules| Energy {
                            board: true,
                            joules,
                            seconds,
                        })
                        .or_else(|| {
                            sample.gpu_energy.double(6).map(|joules| Energy {
                                board: false,
                                joules,
                                seconds,
                            })
                        })
                });
                let watts = if let Some(current) = energy {
                    self.previous
                        .insert(address, current)
                        .and_then(|previous| power(previous, current))
                } else {
                    self.previous.remove(&address);
                    None
                };
                output.insert(
                    address,
                    Reading {
                        power_watts: watts,
                        temperature_celsius: sample
                            .gpu_temperature
                            .double(5)
                            .filter(|v| *v <= 200.0),
                    },
                );
            }
            self.previous.retain(|key, _| output.contains_key(key));
        }
        output
    }
}
impl Drop for Intel {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.context as _);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn igcl_abi_and_energy_units_support_resets_are_checked() {
        assert_eq!(size_of::<InitArgs>(), 36);
        assert_eq!(size_of::<PciProperties>(), 64);
        assert_eq!(size_of::<Item>(), 24);
        assert_eq!(size_of::<PowerTelemetry>(), 1024);
        let item = Item {
            supported: 1,
            units: 6,
            kind: 9,
            bits: 123.0f64.to_bits(),
        };
        assert_eq!(item.double(6), Some(123.0));
        assert_eq!(item.double(4), None);
        assert_eq!(
            Item {
                supported: 0,
                ..item
            }
            .double(6),
            None
        );
        assert_eq!(
            power(
                Energy {
                    board: true,
                    joules: 100.0,
                    seconds: 1.0
                },
                Energy {
                    board: true,
                    joules: 110.0,
                    seconds: 3.0
                }
            ),
            Some(5.0)
        );
        assert_eq!(
            power(
                Energy {
                    board: true,
                    joules: 100.0,
                    seconds: 1.0
                },
                Energy {
                    board: false,
                    joules: 110.0,
                    seconds: 3.0
                }
            ),
            None
        );
        assert_eq!(
            power(
                Energy {
                    board: true,
                    joules: 100.0,
                    seconds: 1.0
                },
                Energy {
                    board: true,
                    joules: 1.0,
                    seconds: 3.0
                }
            ),
            None
        );
        assert_eq!(
            power(
                Energy {
                    board: true,
                    joules: 100.0,
                    seconds: 1.0
                },
                Energy {
                    board: true,
                    joules: 100.0,
                    seconds: 3.0
                }
            ),
            Some(0.0)
        );
    }
}
