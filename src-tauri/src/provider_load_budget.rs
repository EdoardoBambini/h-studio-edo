//! Wait for cold-load measurements and check known dedicated GPU allocations.
use super::{device_usage, Policy};
use crate::{
    gpu_memory::{self, GpuMemorySnapshot},
    runner::{fit_plan, fit_vram_budget},
    settings::{ModelProfile, Settings},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MIB: u64 = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum VramAdmission {
    Fits,
    AwaitingMeasurement,
    NeedsIdleRelease(BTreeSet<String>),
    Reject(String),
}

fn placement_is_fixed(profile: &ModelProfile, settings: &Settings) -> bool {
    profile
        .gpu_layers
        .as_deref()
        .unwrap_or(&settings.gpu_layers)
        != "auto"
        || !crate::library::profile_memory_fit_enabled(profile, settings)
}

pub(super) fn uses_fixed_dedicated_placement(policy: &Policy, alias: &str) -> bool {
    policy.dedicated.contains(alias)
        && policy.settings.as_ref().is_some_and(|settings| {
            settings
                .model_profiles
                .iter()
                .find(|profile| profile.api_alias == alias)
                .is_some_and(|profile| placement_is_fixed(profile, settings))
        })
}

pub(super) fn check_cold_load(policy: &Policy, rows: &[Value], alias: &str) -> VramAdmission {
    let Some(settings) = policy
        .settings
        .as_ref()
        .filter(|s| s.memory_protection_enabled())
    else {
        return VramAdmission::Fits;
    };
    if awaiting_measurement(settings, rows, alias) {
        return VramAdmission::AwaitingMeasurement;
    }
    let Some(report) = policy.fit.as_ref().and_then(|fit| fit.report.as_ref()) else {
        return VramAdmission::Fits;
    };
    if !uses_fixed_dedicated_placement(policy, alias) {
        // The pinned runtime's `min` can report the unfitted GPU placement
        // even when Auto can move layers to RAM. Its live fit decides where
        // those layers go using the same profile reserve and limit.
        return VramAdmission::Fits;
    }
    let snapshots = gpu_memory::sample();
    check_budget(settings, rows, alias, |name| {
        fit_plan::dedicated_device(report, name, &snapshots)
    })
}

fn awaiting_measurement(settings: &Settings, rows: &[Value], alias: &str) -> bool {
    settings.runner_path.is_empty()
        && rows
            .iter()
            .find(|row| row["id"] == alias)
            .is_some_and(|row| {
                matches!(
                    row.pointer("/memory/status").and_then(Value::as_str),
                    Some("unmeasured" | "measuring")
                )
            })
}

fn device_rows<'a>(row: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    row["memory"][field]["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|device| device["kind"] == "device")
}

fn check_budget<'a>(
    settings: &Settings,
    rows: &[Value],
    alias: &str,
    lookup: impl Fn(&str) -> Option<&'a GpuMemorySnapshot>,
) -> VramAdmission {
    let Some(candidate) = rows.iter().find(|row| row["id"] == alias) else {
        return VramAdmission::Fits;
    };
    // For fixed placement, min retains the chosen layer placement and uses
    // the smallest allowed context when only the context is Auto.
    let mut requirements = BTreeMap::new();
    for device in device_rows(candidate, "min") {
        let Some(gpu) = device["name"].as_str().and_then(&lookup) else {
            continue;
        };
        let Some(bytes) = device_usage(device).filter(|bytes| *bytes > 0) else {
            continue;
        };
        let (_, needed) = requirements.entry(&gpu.id).or_insert((gpu, 0u64));
        *needed = needed.saturating_add(bytes);
    }
    let mut victims = BTreeSet::new();
    for (gpu, needed) in requirements.into_values() {
        let Some(total) = gpu.total_bytes.filter(|total| *total > 0) else {
            continue;
        };
        let Some((_, limit)) = fit_vram_budget(settings, total) else {
            continue;
        };
        if needed > limit {
            return VramAdmission::Reject(insufficient(gpu, needed, limit));
        }
        let Some(available) = gpu.available_bytes.filter(|free| *free <= total) else {
            continue;
        };
        // The physical counter already includes all resident models and
        // external applications. Remove that usage once, from the policy cap.
        let headroom = limit.saturating_sub(total - available);
        if needed <= headroom {
            continue;
        }
        let mut reclaimable = 0u64;
        let mut uncertain = false;
        let mut unmeasured_peer = false;
        let mut candidates = BTreeSet::new();
        for peer in rows {
            let Some(id) = peer["id"].as_str().filter(|id| *id != alias) else {
                continue;
            };
            let state = peer.pointer("/status/value").and_then(Value::as_str);
            if !matches!(state, Some("loaded" | "loading" | "unloading")) {
                continue;
            }
            let has_measurement = peer
                .pointer("/memory/effective/devices")
                .is_some_and(Value::is_array);
            let usage = device_rows(peer, "effective")
                .filter(|d| {
                    d["name"]
                        .as_str()
                        .and_then(&lookup)
                        .is_some_and(|other| other.id == gpu.id)
                })
                .filter_map(device_usage)
                .fold(0u64, u64::saturating_add);
            if usage > 0 {
                candidates.insert(id.to_owned());
                reclaimable = reclaimable.saturating_add(usage);
            } else if !has_measurement {
                // A changing instance can change the device counters while
                // we wait. Wait only for a peer with a measured matching GPU.
                if matches!(state, Some("loading" | "unloading"))
                    && device_rows(peer, "min").any(|d| {
                        d["name"]
                            .as_str()
                            .and_then(&lookup)
                            .is_some_and(|other| other.id == gpu.id)
                            && device_usage(d).is_some_and(|bytes| bytes > 0)
                    })
                {
                    candidates.insert(id.to_owned());
                    uncertain = true;
                } else {
                    unmeasured_peer = true;
                }
            }
        }
        // If current usage already exceeds the budget, reclaim both that
        // excess and room for the new model.
        let free_after_release = available.saturating_add(reclaimable).min(total);
        let recoverable = limit.saturating_sub(total - free_after_release);
        if needed > recoverable && !uncertain {
            if unmeasured_peer {
                // Let the native router resolve the unmeasured peer rather
                // than claiming its device cannot make room.
                continue;
            }
            return VramAdmission::Reject(insufficient(gpu, needed, headroom));
        }
        victims.extend(candidates);
    }
    if victims.is_empty() {
        VramAdmission::Fits
    } else {
        VramAdmission::NeedsIdleRelease(victims)
    }
}

fn insufficient(gpu: &GpuMemorySnapshot, needed: u64, allowed: u64) -> String {
    format!(
        "Not enough GPU memory to load this model within the configured budget. {} needs {} MiB for this model and has {} MiB available for it. Use fewer GPU layers, reduce context, close other applications, or adjust Memory protection.",
        gpu.name,
        needed.div_ceil(MIB),
        allowed / MIB,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu_memory::MemoryKind, settings::MemoryProtectionMode};
    use serde_json::json;

    const GIB: u64 = 1024 * MIB;

    fn gpu(id: &str, free: Option<u64>) -> GpuMemorySnapshot {
        GpuMemorySnapshot {
            id: id.into(),
            name: format!("GPU {id}"),
            memory_kind: MemoryKind::Dedicated,
            total_bytes: Some(16 * GIB),
            used_bytes: free.map(|available| 16 * GIB - available),
            available_bytes: free,
            utilization_percent: None,
            temperature_celsius: None,
            power_watts: None,
        }
    }

    fn model(alias: &str, state: &str, field: &str, device: &str, usage: u64) -> Value {
        json!({
            "id": alias, "status": {"value": state},
            "memory": {(field): {"devices": [{"kind":"device", "name":device,
                "model":usage, "context":0, "compute":0}]}}
        })
    }

    #[test]
    fn fixed_layers_apply_the_budget_even_with_auto_context() {
        let mut settings = Settings::default();
        let profile = ModelProfile::default();
        assert!(!placement_is_fixed(&profile, &settings));
        settings.gpu_layers = "all".into();
        assert!(placement_is_fixed(&profile, &settings));
    }

    #[test]
    fn known_capacity_rejects_a_fixed_placement_larger_than_custom_cap() {
        let gpu = gpu("a", None);
        let settings = Settings {
            memory_protection_mode: MemoryProtectionMode::Custom,
            runner_vram_limit_mib: 4 * 1024,
            ..Default::default()
        };
        let rows = [model("cold", "unloaded", "min", "Vulkan0", 5 * GIB)];
        let decision = check_budget(&settings, &rows, "cold", |_| Some(&gpu));
        assert!(matches!(decision, VramAdmission::Reject(error) if error.contains("4096 MiB")));
    }

    #[test]
    fn recovery_targets_only_peers_on_the_device_that_needs_room() {
        let a = gpu("a", Some(2 * GIB));
        let b = gpu("b", Some(2 * GIB));
        let rows = [
            model("cold", "unloaded", "min", "Vulkan0", 3 * GIB),
            model("peer", "loaded", "effective", "CUDA0", 2 * GIB),
            model("unrelated", "loaded", "effective", "Vulkan1", 12 * GIB),
        ];
        let lookup = |id: &str| match id {
            "Vulkan0" | "CUDA0" => Some(&a),
            "Vulkan1" => Some(&b),
            _ => None,
        };
        assert_eq!(
            check_budget(&Settings::default(), &rows, "cold", lookup),
            VramAdmission::NeedsIdleRelease(["peer".into()].into_iter().collect())
        );
        let strict = Settings {
            memory_protection_mode: MemoryProtectionMode::Strict,
            ..Default::default()
        };
        assert!(matches!(
            check_budget(&strict, &rows, "cold", lookup),
            VramAdmission::Reject(_)
        ));
    }

    #[test]
    fn absent_telemetry_does_not_invent_a_rejection() {
        let rows = [model("cold", "unloaded", "min", "Vulkan0", 12 * GIB)];
        assert_eq!(
            check_budget(&Settings::default(), &rows, "cold", |_| None),
            VramAdmission::Fits
        );
    }

    #[test]
    fn waits_only_for_an_explicit_pending_measurement_from_the_bundled_runtime() {
        let settings = Settings::default();
        let row = |status| json!({"id":"cold", "memory":{"status":status}});
        assert!(awaiting_measurement(&settings, &[row("measuring")], "cold"));
        assert!(awaiting_measurement(
            &settings,
            &[row("unmeasured")],
            "cold"
        ));
        assert!(!awaiting_measurement(&settings, &[row("failed")], "cold"));
        assert!(!awaiting_measurement(&settings, &[], "cold"));
        let custom = Settings {
            runner_path: "custom-llama-server".into(),
            ..settings
        };
        assert!(!awaiting_measurement(&custom, &[row("measuring")], "cold"));
    }
}
