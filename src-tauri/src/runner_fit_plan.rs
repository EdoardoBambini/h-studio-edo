//! Stable planning snapshot for automatic CPU/unified-memory allocations.
//! Sampling during ordinary catalogue edits would spuriously change unrelated
//! presets. Refresh this snapshot only when the provider process starts.
use super::{memory_guard, runtime_selection::RuntimeDevices};
use crate::{library, settings::Settings};
use std::collections::BTreeMap;
use sysinfo::System;

const MIB: u64 = 1024 * 1024;
#[derive(Clone, Debug)]
struct FitDevice {
    backend: String,
    memory_kind: String,
    total: Option<u64>,
    free: Option<u64>,
}
#[derive(Clone, Debug)]
pub(super) struct FitMemoryPlan {
    total: u64,
    available: u64,
    devices: BTreeMap<String, FitDevice>,
}
impl FitMemoryPlan {
    pub(super) fn capture(report: Option<&RuntimeDevices>) -> Self {
        let mut system = System::new();
        system.refresh_memory();
        Self::from_capacity(
            system.total_memory(),
            super::memory_guard::available_memory(&system),
            report,
        )
    }
    fn from_capacity(total: u64, available: u64, report: Option<&RuntimeDevices>) -> Self {
        Self {
            total,
            available: available.min(total),
            devices: report
                .map(|report| {
                    report
                        .devices
                        .iter()
                        .map(|device| {
                            (
                                device.id.clone(),
                                FitDevice {
                                    backend: device.backend.clone(),
                                    memory_kind: device.memory_kind.clone(),
                                    total: device
                                        .total_memory_mib
                                        .checked_mul(MIB)
                                        .filter(|value| *value > 0),
                                    free: device
                                        .free_memory_mib
                                        .and_then(|mib| mib.checked_mul(MIB)),
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
    fn target(&self, settings: &Settings, selected: &str) -> Option<Vec<u64>> {
        let (reserve, limit) = memory_guard::fit_ram_budget(settings, self.total)?;
        if selected == "none" {
            // Native CPU-only fit compares allocations against total RAM,
            // rather than currently available RAM. Translate both the process
            // budget and startup system headroom into that same reference.
            let usable = self.available.saturating_sub(reserve).min(limit);
            return Some(vec![self.total.saturating_sub(usable).div_ceil(MIB)]);
        }
        let devices = selected
            .split(',')
            .map(|id| self.devices.get(id))
            .collect::<Option<Vec<_>>>()?;
        if devices
            .iter()
            .all(|device| device.memory_kind == "dedicated")
        {
            return devices
                .iter()
                .map(|device| {
                    let total = device.total?;
                    let reserve = if settings.vram_reserve_mib == 0 {
                        (1024 * MIB).min(total / 4)
                    } else {
                        u64::from(settings.vram_reserve_mib) * MIB
                    };
                    let maximum = total.saturating_sub(reserve);
                    let limit = if settings.runner_vram_limit_mib == 0 {
                        maximum
                    } else {
                        maximum.min(u64::from(settings.runner_vram_limit_mib) * MIB)
                    };
                    Some(total.saturating_sub(limit).div_ceil(MIB))
                })
                .collect();
        }
        if devices.len() != 1 {
            return None;
        }
        let device = devices[0];
        if device.backend != "metal" || device.memory_kind != "unified" {
            return None;
        }
        // Metal's reported free capacity is its recommended working set minus
        // this process's allocations, NOT global free system RAM. Limit that
        // initial allowance against the independently measured RAM headroom.
        let usable = self.available.saturating_sub(reserve).min(limit);
        let target = device.free?.saturating_sub(usable);
        let gpu_margin = if settings.vram_reserve_mib == 0 {
            1024
        } else {
            u64::from(settings.vram_reserve_mib)
        };
        Some(vec![target.div_ceil(MIB).max(gpu_margin)])
    }
    pub(super) fn apply(
        &self,
        settings: &Settings,
        auto_device: Option<&str>,
        ini: String,
    ) -> String {
        if !settings.memory_protection_enabled {
            return ini;
        }
        let inherited = if settings.device.is_empty() {
            auto_device.unwrap_or("")
        } else {
            &settings.device
        };
        let targets = settings
            .effective_profiles()
            .into_iter()
            .filter(|profile| {
                profile.enabled && library::profile_memory_fit_enabled(profile, settings)
            })
            .filter_map(|profile| {
                let selected = if library::profile_uses_cpu_auto_context(&profile, settings) {
                    "none"
                } else {
                    profile.device.as_deref().unwrap_or(inherited)
                };
                self.target(settings, selected)
                    .map(|target| (profile.api_alias, target))
            })
            .collect::<BTreeMap<_, _>>();
        if targets.is_empty() {
            return ini;
        }
        let mut output = String::with_capacity(ini.len() + targets.len() * 32);
        for line in ini.lines() {
            output.push_str(line);
            output.push('\n');
            if let Some(alias) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                if let Some(target) = targets.get(alias) {
                    output.push_str(&format!(
                        "fit-target = {}\n",
                        target
                            .iter()
                            .map(u64::to_string)
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runner::runtime_selection::{RuntimeCapabilities, RuntimeDevice, RuntimeRecommendation},
        settings::{ModelProfile, AUTO_CONTEXT},
    };
    const GIB: u64 = 1024 * MIB;
    fn report() -> RuntimeDevices {
        RuntimeDevices {
            devices: vec![
                RuntimeDevice {
                    id: "MTL0".into(),
                    backend: "metal".into(),
                    memory_kind: "unified".into(),
                    free_memory_mib: Some(12 * 1024),
                    ..Default::default()
                },
                RuntimeDevice {
                    id: "Vulkan0".into(),
                    backend: "vulkan".into(),
                    memory_kind: "dedicated".into(),
                    total_memory_mib: 24 * 1024,
                    free_memory_mib: Some(24 * 1024),
                    ..Default::default()
                },
                RuntimeDevice {
                    id: "CUDA0".into(),
                    backend: "cuda".into(),
                    memory_kind: "dedicated".into(),
                    total_memory_mib: 16 * 1024,
                    free_memory_mib: Some(12 * 1024),
                    ..Default::default()
                },
            ],
            warning: None,
            recommended: RuntimeRecommendation {
                backend: "metal".into(),
                device_ids: vec!["MTL0".into()],
                name: "Metal".into(),
            },
            capabilities: RuntimeCapabilities {
                vulkan_memory_workaround: false,
                cuda_larger_launch_queues: false,
            },
        }
    }
    fn configuration() -> Settings {
        Settings {
            model_profiles: vec![
                ModelProfile {
                    id: "auto".into(),
                    api_alias: "auto".into(),
                    context_size: Some(AUTO_CONTEXT),
                    ..Default::default()
                },
                ModelProfile {
                    id: "fixed".into(),
                    api_alias: "fixed".into(),
                    context_size: Some(4096),
                    gpu_layers: Some("all".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }
    #[test]
    fn startup_plan_aligns_cpu_and_metal_with_process_budget_and_ram_reserve() {
        let plan = FitMemoryPlan::from_capacity(16 * GIB, 8 * GIB, Some(&report()));
        let settings = configuration();
        assert_eq!(plan.target(&settings, "none"), Some(vec![10240]));
        let idle_system = FitMemoryPlan::from_capacity(16 * GIB, 16 * GIB, Some(&report()));
        assert_eq!(idle_system.target(&settings, "none"), Some(vec![4096]));
        assert_eq!(plan.target(&settings, "MTL0"), Some(vec![6144]));
        assert_eq!(plan.target(&settings, "Vulkan0"), Some(vec![1024]));
        assert_eq!(plan.target(&settings, "missing"), None);
        assert_eq!(plan.target(&settings, "MTL0,MTL1"), None);
        let disabled = Settings {
            memory_protection_enabled: false,
            ..settings
        };
        assert_eq!(plan.target(&disabled, "MTL0"), None);
    }
    #[test]
    fn hot_catalog_edits_reuse_the_snapshot_and_do_not_modify_fixed_allocations() {
        let plan = FitMemoryPlan::from_capacity(16 * GIB, 8 * GIB, Some(&report()));
        let settings = configuration();
        let ini="[*]\nfit-target = 1024\n[auto]\nctx-size = 0\nfit = on\n[fixed]\nctx-size = 4096\nfit = off\n".to_owned();
        let first = plan.apply(&settings, Some("MTL0"), ini.clone());
        assert!(first.contains("[auto]\nfit-target = 6144\n"));
        assert!(!first.contains("[fixed]\nfit-target"));
        let mut metadata = settings.clone();
        metadata.model_profiles[1].name = "Renamed".into();
        assert_eq!(plan.apply(&metadata, Some("MTL0"), ini.clone()), first);
        let mut cpu_placement = settings.clone();
        cpu_placement.model_profiles[0].gpu_layers = Some("0".into());
        assert!(plan
            .apply(&cpu_placement, Some("MTL0"), ini.clone())
            .contains("[auto]\nfit-target = 10240\n"));
        let mut altered = settings.clone();
        altered.runner_memory_limit_mib = 4096;
        assert_eq!(plan.target(&altered, "MTL0"), Some(vec![8192]));
        let disabled = Settings {
            memory_protection_enabled: false,
            ..settings
        };
        assert_eq!(plan.apply(&disabled, Some("MTL0"), ini.clone()), ini);
    }
    #[test]
    fn dedicated_margins_honor_manual_device_limits_and_device_order() {
        let plan = FitMemoryPlan::from_capacity(64 * GIB, 50 * GIB, Some(&report()));
        let mut settings = configuration();
        settings.runner_vram_limit_mib = 12 * 1024;
        assert_eq!(plan.target(&settings, "Vulkan0"), Some(vec![12 * 1024]));
        assert_eq!(
            plan.target(&settings, "CUDA0,Vulkan0"),
            Some(vec![4 * 1024, 12 * 1024])
        );
        settings.vram_reserve_mib = 8 * 1024;
        assert_eq!(
            plan.target(&settings, "CUDA0,Vulkan0"),
            Some(vec![8 * 1024, 12 * 1024])
        );
        assert_eq!(plan.target(&settings, "MTL0,Vulkan0"), None);
        assert_eq!(plan.target(&settings, "Vulkan0,missing"), None);
    }
}
