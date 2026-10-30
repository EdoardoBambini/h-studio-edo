//! Read-only Apple Silicon GPU thermal sensors through macmon's maintained SMC
//! adapter. No fan-control, key-writing, helper installation or elevation calls.
use macmon::sources::SMC;
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

struct Sampler {
    smc: Option<SMC>,
    gpu_keys: Vec<String>,
    checked: Option<Instant>,
    sampled: Option<Instant>,
    celsius: Option<f64>,
}
impl Sampler {
    fn new() -> Self {
        Self {
            smc: None,
            gpu_keys: vec![],
            checked: None,
            sampled: None,
            celsius: None,
        }
    }
    fn read(&mut self) -> Option<f64> {
        if self
            .sampled
            .is_some_and(|last| last.elapsed() < Duration::from_secs(2))
        {
            return self.celsius;
        }
        self.sampled = Some(Instant::now());
        self.celsius = None;
        if self.smc.is_none()
            && self
                .checked
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
        {
            self.checked = Some(Instant::now());
            if let Ok(mut smc) = SMC::new() {
                if let Ok(count) = smc.key_count() {
                    // SMC key names and the Tg GPU-family mapping follow the
                    // maintained macmon reader. Type/size checks are enforced
                    // by read_float_val; unavailable keys are not zero degrees.
                    for index in 0..count.min(4096) {
                        if let Ok(key) = smc.key_by_index(index) {
                            if gpu_sensor_key(&key) && smc.read_float_val(&key).is_ok() {
                                self.gpu_keys.push(key);
                            }
                        }
                    }
                    self.gpu_keys.sort();
                    self.gpu_keys.dedup();
                    if !self.gpu_keys.is_empty() {
                        self.smc = Some(smc);
                    }
                }
            }
        }
        if let Some(smc) = &mut self.smc {
            let readings: Vec<f64> = self
                .gpu_keys
                .iter()
                .filter_map(|key| smc.read_float_val(key).ok().map(f64::from))
                .collect();
            self.celsius = temperature_average(&readings);
            if self.celsius.is_none()
                && self
                    .checked
                    .is_some_and(|last| last.elapsed() >= Duration::from_secs(30))
            {
                self.smc = None;
                self.gpu_keys.clear();
                self.checked = Some(Instant::now());
            }
        }
        self.celsius
    }
}
fn gpu_sensor_key(key: &str) -> bool {
    key.len() == 4 && key.starts_with("Tg") && key.bytes().all(|c| c.is_ascii_alphanumeric())
}
fn temperature_average(values: &[f64]) -> Option<f64> {
    let valid: Vec<f64> = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 150.0)
        .collect();
    (!valid.is_empty()).then(|| valid.iter().sum::<f64>() / valid.len() as f64)
}
pub(super) fn sample() -> Option<f64> {
    static SAMPLER: OnceLock<Mutex<Sampler>> = OnceLock::new();
    SAMPLER
        .get_or_init(|| Mutex::new(Sampler::new()))
        .lock()
        .ok()?
        .read()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_gpu_float_sensor_family_and_valid_temperatures_qualify() {
        assert!(gpu_sensor_key("Tg0D"));
        assert!(gpu_sensor_key("Tg1h"));
        for key in ["Tp0D", "TGDD", "Tg", "Tg00x", "Tg💻"] {
            assert!(!gpu_sensor_key(key));
        }
        assert_eq!(
            temperature_average(&[35.0, 37.0, 0.0, -1.0, f64::NAN, f64::INFINITY, 151.0]),
            Some(36.0)
        );
        assert_eq!(temperature_average(&[0.0, -1.0, f64::NAN]), None);
    }
}

/// Adapter-wide counters from maintained macmon IOReport bindings. Sampling
/// sleeps only on its worker, never inside a UI/monitor lock.
#[derive(Clone, Copy, Default)]
pub(super) struct Counters {
    pub checked: bool,
    pub utilization: Option<f64>,
    pub watts: Option<f64>,
}
pub(super) fn counters() -> Counters {
    use std::sync::Arc;
    type Latest = Arc<Mutex<Option<(Instant, Counters)>>>;
    static LATEST: OnceLock<Latest> = OnceLock::new();
    let latest = LATEST.get_or_init(|| {
        let latest: Latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let spawned = std::thread::Builder::new()
            .name("gpu-counters".into())
            .spawn(move || loop {
                let Ok(mut report) = macmon::sources::IOReport::new(vec![
                    ("GPU Stats", None),
                    ("Energy Model", None),
                ]) else {
                    if let Ok(mut value) = output.lock() {
                        *value = Some((
                            Instant::now(),
                            Counters {
                                checked: true,
                                ..Default::default()
                            },
                        ));
                    }
                    std::thread::sleep(Duration::from_secs(30));
                    continue;
                };
                loop {
                    let mut states = vec![];
                    let mut powers = vec![];
                    // The library measures actual time between samples. A changed
                    // scheduling interval must not change the reported watts.
                    for (channels, elapsed_ms) in report.get_samples(2000, 1) {
                        for channel in channels {
                            if channel.group == "GPU Stats" && channel.channel == "GPUPH" {
                                states.extend(macmon::sources::cfio_get_residencies(channel.item));
                            }
                            if channel.group == "Energy Model" && channel.channel == "GPU Energy" {
                                powers.push(energy_watts(
                                    macmon::sources::cfio_integer_value(channel.item),
                                    &channel.unit,
                                    Duration::from_millis(elapsed_ms),
                                ));
                            }
                        }
                    }
                    let counters = Counters {
                        checked: true,
                        utilization: activity_percent(&states),
                        watts: total_power(&powers),
                    };
                    if let Ok(mut value) = output.lock() {
                        *value = Some((Instant::now(), counters));
                    }
                    if counters.utilization.is_none() && counters.watts.is_none() {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_secs(30));
            });
        if spawned.is_err() {
            if let Ok(mut value) = latest.lock() {
                *value = Some((
                    Instant::now(),
                    Counters {
                        checked: true,
                        ..Default::default()
                    },
                ));
            }
        }
        latest
    });
    latest
        .lock()
        .ok()
        .and_then(|value| {
            value.as_ref().map(|(at, sample)| {
                if at.elapsed() <= Duration::from_secs(6) {
                    *sample
                } else {
                    Counters {
                        checked: sample.checked,
                        ..Default::default()
                    }
                }
            })
        })
        .unwrap_or_default()
}
fn energy_watts(energy: i64, unit: &str, elapsed: Duration) -> Option<f64> {
    if energy < 0 || elapsed.is_zero() {
        return None;
    }
    let joules = match unit {
        "mJ" => energy as f64 / 1e3,
        "uJ" => energy as f64 / 1e6,
        "nJ" => energy as f64 / 1e9,
        _ => return None,
    };
    let watts = joules / elapsed.as_secs_f64();
    (watts.is_finite() && watts >= 0.0).then_some(watts)
}
fn total_power(values: &[Option<f64>]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values
        .iter()
        .try_fold(0.0, |sum, value| Some(sum + value.as_ref()?))
        .filter(|value| value.is_finite())
}

fn activity_percent(states: &[(String, i64)]) -> Option<f64> {
    if states.is_empty() || states.iter().any(|(_, count)| *count < 0) {
        return None;
    }
    let idle = |name: &str| matches!(name, "IDLE" | "DOWN" | "OFF");
    if !states.iter().any(|(name, _)| idle(name)) {
        return None;
    }
    let total = states
        .iter()
        .try_fold(0u64, |sum, (_, count)| sum.checked_add(*count as u64))?;
    let active = states
        .iter()
        .filter(|(name, _)| !idle(name))
        .try_fold(0u64, |sum, (_, count)| sum.checked_add(*count as u64))?;
    (total > 0).then(|| 100.0 * active as f64 / total as f64)
}
#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn gpu_energy_requires_named_units_and_actual_sampling_time() {
        assert_eq!(energy_watts(2000, "mJ", Duration::from_secs(2)), Some(1.0));
        assert_eq!(
            energy_watts(2_000_000, "uJ", Duration::from_secs(2)),
            Some(1.0)
        );
        assert_eq!(
            energy_watts(2_000_000_000, "nJ", Duration::from_secs(2)),
            Some(1.0)
        );
        assert_eq!(energy_watts(0, "mJ", Duration::from_secs(2)), Some(0.0));
        assert_eq!(energy_watts(-1, "mJ", Duration::from_secs(2)), None);
        assert_eq!(energy_watts(2000, "mJ", Duration::ZERO), None);
        assert_eq!(energy_watts(2000, "W", Duration::from_secs(2)), None);
        assert_eq!(total_power(&[]), None);
        assert_eq!(total_power(&[Some(1.0), None]), None);
        assert_eq!(total_power(&[Some(1.0), Some(2.0)]), Some(3.0));
    }
    #[test]
    fn residency_uses_active_over_total_and_missing_is_unknown() {
        assert_eq!(
            activity_percent(&[("OFF".into(), 80), ("P0".into(), 10), ("P1".into(), 10)]),
            Some(20.0)
        );
        assert_eq!(activity_percent(&[("IDLE".into(), 100)]), Some(0.0));
        assert_eq!(
            activity_percent(&[("IDLE".into(), 0), ("P0".into(), 100)]),
            Some(100.0)
        );
        assert_eq!(activity_percent(&[("P0".into(), 100)]), None);
        assert_eq!(activity_percent(&[("OFF".into(), 0)]), None);
        assert_eq!(
            activity_percent(&[("OFF".into(), -1), ("P0".into(), 100)]),
            None
        );
    }
}
