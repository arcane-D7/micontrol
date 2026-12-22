//! Read-only Intel Level Zero Sysman telemetry. Missing DLLs and failed API
//! calls produce an honest unknown snapshot rather than fabricated values.
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NpuFrequencyDomain {
    pub actual_mhz: Option<f64>,
    pub request_mhz: Option<f64>,
    pub tdp_mhz: Option<f64>,
    pub efficient_mhz: Option<f64>,
    pub throttle_reasons: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NpuEnergy {
    pub energy_micro_joules: Option<u64>,
    pub timestamp_microseconds: Option<u64>,
    /// Mean watts since the immediately preceding valid call, if available.
    pub derived_power_watts: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NpuSysman {
    pub status: &'static str,
    pub source: &'static str,
    pub frequency_domains: Vec<NpuFrequencyDomain>,
    pub energy: NpuEnergy,
    pub temperature_celsius: Option<f64>,
    pub temperature_sensor_count: Option<u32>,
}

impl NpuSysman {
    fn unknown() -> Self {
        Self {
            status: "unknown",
            source: "Level Zero Sysman",
            frequency_domains: Vec::new(),
            energy: NpuEnergy {
                energy_micro_joules: None,
                timestamp_microseconds: None,
                derived_power_watts: None,
            },
            temperature_celsius: None,
            temperature_sensor_count: None,
        }
    }
}

fn mean_power_watts(previous: (u64, u64), current: (u64, u64)) -> Option<f64> {
    let (old_energy, old_time) = previous;
    let (energy, time) = current;
    let elapsed = time.checked_sub(old_time)?;
    let consumed = energy.checked_sub(old_energy)?;
    if elapsed == 0 {
        return None;
    }
    let watts = consumed as f64 / elapsed as f64; // micro-J / micro-s == W
    watts.is_finite().then_some(watts)
}

#[cfg(windows)]
mod live {
    use super::{mean_power_watts, NpuEnergy, NpuFrequencyDomain, NpuSysman};
    use libloading::Library;
    use std::{
        ffi::c_void,
        sync::{Mutex, OnceLock},
    };

    type Handle = *mut c_void;
    type ResultCode = u32;
    const SUCCESS: u32 = 0;
    const FREQ_STATE: u32 = 0x1b;

    #[repr(C)]
    #[derive(Default)]
    struct FrequencyState {
        stype: u32,
        _padding: u32,
        p_next: *mut c_void,
        current_voltage: f64,
        request: f64,
        tdp: f64,
        efficient: f64,
        actual: f64,
        throttle_reasons: u32,
        _tail_padding: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct EnergyCounter {
        energy: u64,
        timestamp: u64,
    }

    type Init = unsafe extern "system" fn(u32) -> ResultCode;
    type DriverGet = unsafe extern "system" fn(*mut u32, *mut Handle) -> ResultCode;
    type DeviceGet = unsafe extern "system" fn(Handle, *mut u32, *mut Handle) -> ResultCode;
    type EnumDomains = unsafe extern "system" fn(Handle, *mut u32, *mut Handle) -> ResultCode;
    type GetFrequency = unsafe extern "system" fn(Handle, *mut FrequencyState) -> ResultCode;
    type GetEnergy = unsafe extern "system" fn(Handle, *mut EnergyCounter) -> ResultCode;

    static LAST_ENERGY: OnceLock<Mutex<Option<(u64, u64)>>> = OnceLock::new();

    pub(super) fn read() -> NpuSysman {
        let Ok(lib) = (unsafe { Library::new("C:\\Windows\\System32\\ze_loader.dll") }) else {
            return NpuSysman::unknown();
        };
        // Symbols remain borrowed from `lib`, which is held through every call.
        unsafe {
            let Ok(init) = lib.get::<Init>(b"zesInit\0") else {
                return NpuSysman::unknown();
            };
            let Ok(driver_get) = lib.get::<DriverGet>(b"zesDriverGet\0") else {
                return NpuSysman::unknown();
            };
            let Ok(device_get) = lib.get::<DeviceGet>(b"zesDeviceGet\0") else {
                return NpuSysman::unknown();
            };
            let Ok(enum_freq) = lib.get::<EnumDomains>(b"zesDeviceEnumFrequencyDomains\0") else {
                return NpuSysman::unknown();
            };
            let Ok(get_freq) = lib.get::<GetFrequency>(b"zesFrequencyGetState\0") else {
                return NpuSysman::unknown();
            };
            let Ok(enum_power) = lib.get::<EnumDomains>(b"zesDeviceEnumPowerDomains\0") else {
                return NpuSysman::unknown();
            };
            let Ok(get_energy) = lib.get::<GetEnergy>(b"zesPowerGetEnergyCounter\0") else {
                return NpuSysman::unknown();
            };
            if init(0) != SUCCESS {
                return NpuSysman::unknown();
            }
            let mut drivers_count = 0;
            if driver_get(&mut drivers_count, std::ptr::null_mut()) != SUCCESS || drivers_count == 0
            {
                return NpuSysman::unknown();
            }
            let mut drivers = vec![std::ptr::null_mut(); drivers_count as usize];
            if driver_get(&mut drivers_count, drivers.as_mut_ptr()) != SUCCESS {
                return NpuSysman::unknown();
            }
            let mut devices_count = 0;
            if device_get(drivers[0], &mut devices_count, std::ptr::null_mut()) != SUCCESS
                || devices_count == 0
            {
                return NpuSysman::unknown();
            }
            let mut devices = vec![std::ptr::null_mut(); devices_count as usize];
            if device_get(drivers[0], &mut devices_count, devices.as_mut_ptr()) != SUCCESS {
                return NpuSysman::unknown();
            }
            let device = devices[0];

            let mut frequencies = Vec::new();
            let mut count = 0;
            if enum_freq(device, &mut count, std::ptr::null_mut()) == SUCCESS && count > 0 {
                let mut handles = vec![std::ptr::null_mut(); count as usize];
                if enum_freq(device, &mut count, handles.as_mut_ptr()) == SUCCESS {
                    for handle in handles.into_iter().take(count as usize) {
                        let mut state = FrequencyState {
                            stype: FREQ_STATE,
                            ..Default::default()
                        };
                        if get_freq(handle, &mut state) == SUCCESS {
                            frequencies.push(NpuFrequencyDomain {
                                actual_mhz: finite(state.actual),
                                request_mhz: finite(state.request),
                                tdp_mhz: finite(state.tdp),
                                efficient_mhz: finite(state.efficient),
                                throttle_reasons: Some(state.throttle_reasons),
                            });
                        }
                    }
                }
            }
            let mut energy = NpuEnergy {
                energy_micro_joules: None,
                timestamp_microseconds: None,
                derived_power_watts: None,
            };
            let mut count = 0;
            if enum_power(device, &mut count, std::ptr::null_mut()) == SUCCESS && count > 0 {
                let mut handles = vec![std::ptr::null_mut(); count as usize];
                if enum_power(device, &mut count, handles.as_mut_ptr()) == SUCCESS {
                    let mut sample = EnergyCounter::default();
                    if get_energy(handles[0], &mut sample) == SUCCESS {
                        energy.energy_micro_joules = Some(sample.energy);
                        energy.timestamp_microseconds = Some(sample.timestamp);
                        if let Ok(mut previous) =
                            LAST_ENERGY.get_or_init(|| Mutex::new(None)).lock()
                        {
                            energy.derived_power_watts = previous.and_then(|old| {
                                mean_power_watts(old, (sample.energy, sample.timestamp))
                            });
                            *previous = Some((sample.energy, sample.timestamp));
                        }
                    }
                }
            }
            let mut temperature_sensor_count = None;
            if let Ok(enum_temp) = lib.get::<EnumDomains>(b"zesDeviceEnumTemperatureSensors\\0") {
                let mut sensor_count = 0;
                if enum_temp(device, &mut sensor_count, std::ptr::null_mut()) == SUCCESS {
                    temperature_sensor_count = Some(sensor_count);
                }
            }
            NpuSysman {
                status: if frequencies.is_empty() && energy.energy_micro_joules.is_none() {
                    "unknown"
                } else {
                    "available"
                },
                source: "Level Zero Sysman",
                frequency_domains: frequencies,
                energy,
                temperature_celsius: None,
                temperature_sensor_count,
            }
        }
    }

    fn finite(value: f64) -> Option<f64> {
        (value.is_finite() && value >= 0.0).then_some(value)
    }
}

pub fn read_npu_sysman() -> NpuSysman {
    #[cfg(windows)]
    {
        live::read()
    }
    #[cfg(not(windows))]
    {
        NpuSysman::unknown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_watts_only_from_valid_positive_time_delta() {
        assert_eq!(
            mean_power_watts((1_000_000, 10_000), (1_500_000, 20_000)),
            Some(50.0)
        );
        assert_eq!(mean_power_watts((1, 10), (2, 10)), None);
        assert_eq!(mean_power_watts((2, 10), (1, 20)), None);
        assert_eq!(mean_power_watts((1, 20), (2, 10)), None);
    }

    #[test]
    fn unavailable_values_are_none_not_zero() {
        let value = NpuSysman::unknown();
        assert_eq!(value.status, "unknown");
        assert!(value.frequency_domains.is_empty());
        assert_eq!(value.energy.energy_micro_joules, None);
        assert_eq!(value.energy.derived_power_watts, None);
        assert_eq!(value.temperature_celsius, None);
    }

    #[test]
    fn sysman_structure_layout_matches_level_zero_x64() {
        #[repr(C)]
        struct Freq {
            stype: u32,
            pad: u32,
            next: *mut std::ffi::c_void,
            voltage: f64,
            request: f64,
            tdp: f64,
            efficient: f64,
            actual: f64,
            throttle: u32,
            tail: u32,
        }
        #[repr(C)]
        struct Energy {
            energy: u64,
            timestamp: u64,
        }
        assert_eq!(std::mem::size_of::<Freq>(), 64);
        assert_eq!(std::mem::size_of::<Energy>(), 16);
        assert_eq!(std::mem::offset_of!(Freq, actual), 48);
        assert_eq!(std::mem::offset_of!(Freq, throttle), 56);
        assert_eq!(std::mem::offset_of!(Energy, energy), 0);
        assert_eq!(std::mem::offset_of!(Energy, timestamp), 8);
    }
}
