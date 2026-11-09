//! Automatic allocation plans. Catalog edits reuse their stable baseline; each
//! actual cold load refreshes the target of that unloaded profile only.
use super::{memory_budget, runtime_selection::RuntimeDevices};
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
    physical_total: Option<u64>,
}
#[derive(Clone, Debug)]
pub(crate) struct FitMemoryPlan {
    total: u64,
    available: u64,
    devices: BTreeMap<String, FitDevice>,
}
impl FitMemoryPlan {
    pub(crate) fn capture(report: Option<&RuntimeDevices>) -> Self {
        let mut system = System::new();
        system.refresh_memory();
        let mut plan = Self::from_capacity(system.total_memory(), super::memory_budget::available_memory(&system), report);
        if let Some(report) = report {
            let snapshots = crate::gpu_memory::sample();
            let dedicated = report.devices.iter().filter(|d| d.memory_kind == "dedicated").collect::<Vec<_>>();
            let physical = snapshots.iter().filter(|d| d.memory_kind == crate::gpu_memory::MemoryKind::Dedicated).collect::<Vec<_>>();
            for device in dedicated.iter() {
                if let Some(total) = physical_capacity(device, dedicated.len(), &physical) {
                    if let Some(entry) = plan.devices.get_mut(&device.id) { entry.physical_total = Some(total); }
                }
            }
        }
        plan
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
                                    physical_total: None,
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
        let (reserve, limit) = memory_budget::fit_ram_budget(settings, self.total)?;
        if selected == "none" {
            // Native CPU-only fit compares allocations against total RAM,
            // rather than currently available RAM. Translate both the process
            // budget and startup system headroom into that same reference.
            let usable = self.available.saturating_sub(reserve).min(limit).saturating_sub(memory_budget::operating_headroom(self.total));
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
                    let native_total = device.total?;
                    let total = device.physical_total.unwrap_or(native_total);
                    let (_, limit) = memory_budget::fit_vram_budget(settings, total)?;
                    Some(native_total.saturating_sub(limit.saturating_sub(memory_budget::operating_headroom(total))).div_ceil(MIB))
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
        let usable = self.available.saturating_sub(reserve).min(limit).saturating_sub(memory_budget::operating_headroom(self.total));
        let target = device.free?.saturating_sub(usable);
        let gpu_margin = u64::from(settings.memory_unified_device_margin_mib()).min(self.total.div_ceil(MIB) / 4);
        Some(vec![target.div_ceil(MIB).max(gpu_margin)])
    }
    pub(crate) fn apply(
        &self,
        settings: &Settings,
        auto_device: Option<&str>,
        ini: String,
    ) -> String {
        if !settings.memory_protection_enabled() {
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

fn physical_capacity(device: &super::runtime_selection::RuntimeDevice, native_count: usize, physical: &[&crate::gpu_memory::GpuMemorySnapshot]) -> Option<u64> {
    physical_device(device, native_count, physical)?.total_bytes
}

pub(crate) fn dedicated_device<'a>(
    report: &RuntimeDevices,
    native_id: &str,
    snapshots: &'a [crate::gpu_memory::GpuMemorySnapshot],
) -> Option<&'a crate::gpu_memory::GpuMemorySnapshot> {
    let dedicated = report.devices.iter().filter(|device| device.memory_kind == "dedicated");
    let device = dedicated.clone().find(|device| device.id == native_id)?;
    let physical = snapshots
        .iter()
        .filter(|gpu| gpu.memory_kind == crate::gpu_memory::MemoryKind::Dedicated)
        .collect::<Vec<_>>();
    physical_device(device, dedicated.count(), &physical)
}

fn physical_device<'a>(
    device: &super::runtime_selection::RuntimeDevice,
    native_count: usize,
    physical: &[&'a crate::gpu_memory::GpuMemorySnapshot],
) -> Option<&'a crate::gpu_memory::GpuMemorySnapshot> {
    fn unique<'a>(mut matches: impl Iterator<Item = &'a crate::gpu_memory::GpuMemorySnapshot>) -> Option<&'a crate::gpu_memory::GpuMemorySnapshot> {
        let gpu = matches.next()?;
        matches.next().is_none().then_some(gpu)
    }
    if let Some(pci)=device.hardware_id.as_deref().and_then(|id|id.strip_prefix("pci:")) {
        if let Some(gpu)=unique(physical.iter().copied().filter(|gpu|gpu.id.rsplit('/').next().is_some_and(|id|id.eq_ignore_ascii_case(pci)))) {return Some(gpu);}
    }
    unique(physical.iter().copied().filter(|gpu|gpu.name.eq_ignore_ascii_case(&device.name)))
        .or_else(||(native_count==1 && physical.len()==1).then(||physical[0]))
}

/// Replace one parameter in one section without regenerating other profiles.
/// Preserving byte-identical active presets prevents a native reload evicting
/// unrelated generations. The caller owns the shared preset transaction lock.
pub(crate) fn replace_section_value(ini: &str, alias: &str, key: &str, value: &str) -> Result<String, String> {
    let header = format!("[{alias}]");
    let mut found = false;
    let mut selected = false;
    let mut output = String::with_capacity(ini.len() + value.len() + 30);
    for line in ini.lines() {
        if line.starts_with('[') && line.ends_with(']') {
            selected = line == header;
            output.push_str(line); output.push('\n');
            if selected { found = true; output.push_str(&format!("{key} = {value}\n")); }
        } else if !(selected && line.split_once('=').is_some_and(|(name,_)| name.trim() == key)) {
            output.push_str(line); output.push('\n');
        }
    }
    if !found { return Err("The model profile is no longer available".into()); }
    Ok(output)
}

/// Catalog regeneration must not reset a cold-load fit target on an otherwise
/// unchanged active profile. Real allocation/profile changes still invalidate it.
pub(super) fn preserve_live_targets(previous: &str, next: String, protection_enabled: bool) -> String {
    if !protection_enabled { return next; }
    fn sections(ini: &str) -> BTreeMap<String, (String, Option<String>)> {
        let mut result = BTreeMap::new(); let mut alias = String::new();
        for line in ini.lines() {
            if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) { alias = name.into(); }
            let entry: &mut (String, Option<String>) = result.entry(alias.clone()).or_default();
            if let Some((name,value)) = line.split_once('=') {
                if name.trim() == "fit-target" { entry.1 = Some(value.trim().into()); continue; }
            }
            entry.0.push_str(line); entry.0.push('\n');
        } result
    }
    let old = sections(previous); let new = sections(&next); let mut result = next;
    for (alias, (text, target)) in old {
        if alias == "*" || alias.is_empty() { continue; }
        if new.get(&alias).is_some_and(|(next,_)| *next == text) {
            if let Some(target) = target { result = replace_section_value(&result, &alias, "fit-target", &target).unwrap_or(result); }
        }
    } result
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
    fn equal_gpu_names_require_a_unique_pci_identity_for_physical_capacity() {
        let gpu=|id:&str,total|crate::gpu_memory::GpuMemorySnapshot {id:id.into(),name:"Same GPU".into(),memory_kind:crate::gpu_memory::MemoryKind::Dedicated,total_bytes:Some(total),used_bytes:None,available_bytes:None,utilization_percent:None,temperature_celsius:None,power_watts:None};
        let first=gpu("/sys/devices/0000:07:00.0",8*GIB);let second=gpu("/sys/devices/0000:11:00.0",16*GIB);let physical=vec![&first,&second];
        let mut device=RuntimeDevice {name:"Same GPU".into(),hardware_id:Some("pci:0000:11:00.0".into()),..Default::default()};
        assert_eq!(physical_capacity(&device,2,&physical),Some(16*GIB));
        device.hardware_id=None;assert_eq!(physical_capacity(&device,2,&physical),None);
    }

    #[test]
    fn target_cushion_covers_the_reported_physical_capacity_gap() {
        let mut plan = FitMemoryPlan::from_capacity(64*GIB,50*GIB,Some(&report()));
        plan.devices.get_mut("Vulkan0").unwrap().physical_total=Some(24560*MIB);
        let target=plan.target(&configuration(),"Vulkan0").unwrap()[0];
        assert!(target>=1024+16+491,"Native heap minus physical capacity must be included");
        let allowed=24576*MIB-target*MIB;
        assert!(allowed < 23536*MIB-400*MIB);
    }

    #[test]
    fn cold_target_refresh_and_catalog_regeneration_preserve_other_model_arguments() {
        let old="[*]\nfit-target = 1024\n[working]\nfit-target = 1824\nctx-size = 0\nmodel-draft = helper.gguf\nubatch-size = 256\n[cold]\nfit-target = 1024\nctx-size = 0\n";
        let refreshed=replace_section_value(old,"cold","fit-target","2300").unwrap();
        assert_eq!(refreshed.split("[cold]").next(),old.split("[cold]").next());
        let regenerated=old.to_owned();
        let preserved=preserve_live_targets(&refreshed,regenerated,true);
        assert_eq!(preserved,refreshed);
        let off="[*]\nfit-target = 1024\n[working]\nctx-size = 0\nmodel-draft = helper.gguf\nubatch-size = 256\n[cold]\nctx-size = 0\n".to_owned();
        assert_eq!(preserve_live_targets(&refreshed,off.clone(),false),off,"Turning protection Off must remove its old local allocation budgets");
        let changed=old.replace("ubatch-size = 256","ubatch-size = 128");
        let changed=preserve_live_targets(&refreshed,changed,true);
        assert!(changed.contains("[working]\nfit-target = 1824\n"),"Caller marks real allocation changes independently");
        assert!(changed.contains("ubatch-size = 128"));
        assert!(replace_section_value(old,"missing","fit-target","2000").is_err());
    }

    #[test]
    fn startup_plan_aligns_cpu_and_metal_with_process_budget_and_ram_reserve() {
        let plan = FitMemoryPlan::from_capacity(16 * GIB, 8 * GIB, Some(&report()));
        let settings = configuration();
        assert_eq!(plan.target(&settings, "none"), Some(vec![10568]));
        let idle_system = FitMemoryPlan::from_capacity(16 * GIB, 16 * GIB, Some(&report()));
        assert_eq!(idle_system.target(&settings, "none"), Some(vec![4424]));
        assert_eq!(plan.target(&settings, "MTL0"), Some(vec![6472]));
        assert_eq!(plan.target(&settings, "Vulkan0"), Some(vec![1516]));
        assert_eq!(plan.target(&settings, "missing"), None);
        assert_eq!(plan.target(&settings, "MTL0,MTL1"), None);
        let disabled = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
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
        assert!(first.contains("[auto]\nfit-target = 6472\n"));
        assert!(!first.contains("[fixed]\nfit-target"));
        let mut metadata = settings.clone();
        metadata.model_profiles[1].name = "Renamed".into();
        assert_eq!(plan.apply(&metadata, Some("MTL0"), ini.clone()), first);
        let mut cpu_placement = settings.clone();
        cpu_placement.model_profiles[0].gpu_layers = Some("0".into());
        assert!(plan
            .apply(&cpu_placement, Some("MTL0"), ini.clone())
            .contains("[auto]\nfit-target = 10568\n"));
        let mut altered = settings.clone();
        altered.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
        altered.runner_memory_limit_mib = 4096;
        assert_eq!(plan.target(&altered, "MTL0"), Some(vec![8520]));
        let disabled = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
            ..settings
        };
        assert_eq!(plan.apply(&disabled, Some("MTL0"), ini.clone()), ini);
    }
    #[test]
    fn dedicated_margins_honor_manual_device_limits_and_device_order() {
        let plan = FitMemoryPlan::from_capacity(64 * GIB, 50 * GIB, Some(&report()));
        let mut settings = configuration();
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
        settings.runner_vram_limit_mib = 12 * 1024;
        assert_eq!(plan.target(&settings, "Vulkan0"), Some(vec![12 * 1024 + 492]));
        assert_eq!(
            plan.target(&settings, "CUDA0,Vulkan0"),
            Some(vec![4 * 1024 + 328, 12 * 1024 + 492])
        );
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
        settings.vram_reserve_mib = 8 * 1024;
        assert_eq!(
            plan.target(&settings, "CUDA0,Vulkan0"),
            Some(vec![8 * 1024 + 328, 12 * 1024 + 492])
        );
        assert_eq!(plan.target(&settings, "MTL0,Vulkan0"), None);
        assert_eq!(plan.target(&settings, "Vulkan0,missing"), None);
    }

    #[test]
    fn dedicated_fit_uses_preset_margins_including_relaxed_zero() {
        let plan = FitMemoryPlan::from_capacity(64 * GIB, 50 * GIB, Some(&report()));
        for (mode, margin) in [(crate::settings::MemoryProtectionMode::Strict, 2048),
            (crate::settings::MemoryProtectionMode::Balanced, 1024), (crate::settings::MemoryProtectionMode::Relaxed, 0)] {
            let settings = Settings {memory_protection_mode:mode, vram_reserve_mib:8192, runner_vram_limit_mib:4096, ..configuration()};
            assert_eq!(plan.target(&settings, "Vulkan0"), Some(vec![margin + 492]));
        }
    }
    #[test]
    fn unified_custom_fitting_does_not_use_hidden_dedicated_vram_controls() {
        let plan = FitMemoryPlan::from_capacity(16 * GIB, 8 * GIB, Some(&report()));
        let settings = Settings {memory_protection_mode:crate::settings::MemoryProtectionMode::Custom, ..configuration()};
        let mut hidden = settings.clone();
        hidden.vram_reserve_mib = 8192;
        hidden.runner_vram_limit_mib = 4096;
        assert_eq!(plan.target(&settings, "MTL0"), plan.target(&hidden, "MTL0"));
        assert_eq!(plan.target(&settings, "none"), plan.target(&hidden, "none"));
        assert_ne!(plan.target(&settings, "Vulkan0"), plan.target(&hidden, "Vulkan0"));
    }
    #[test]
    fn unified_strict_margin_uses_physical_ram_instead_of_metal_working_set() {
        let mut devices = report();
        let metal = devices.devices.iter_mut().find(|device| device.id == "MTL0").unwrap();
        metal.total_memory_mib = 6 * 1024;
        metal.free_memory_mib = Some(6 * 1024);
        let plan = FitMemoryPlan::from_capacity(8 * GIB, 8 * GIB, Some(&devices));
        let settings = Settings {memory_protection_mode:crate::settings::MemoryProtectionMode::Strict, ..configuration()};
        assert_eq!(plan.target(&settings,"MTL0"),Some(vec![2048]));
    }
}

#[cfg(test)]
mod native_audit {
    use super::*;
    use crate::{runner::Runner,settings::{ModelProfile,AUTO_CONTEXT}};
    use serde_json::{json,Value};
    use std::{path::PathBuf,time::Duration};

    /// Real pinned engine, isolated presets/ports/cache. Run with
    /// HSTUDIO_AUDIT_BINARY=/.../llama-server HSTUDIO_AUDIT_MODEL=/.../small.gguf
    /// cargo test --lib cold_fit_preserves_resident_model_native -- --ignored --nocapture
    #[tokio::test(flavor="multi_thread",worker_threads=4)]
    #[ignore="requires an explicit native runtime and small local GGUF"]
    async fn cold_fit_preserves_resident_model_native() {
        let binary=PathBuf::from(std::env::var("HSTUDIO_AUDIT_BINARY").expect("HSTUDIO_AUDIT_BINARY"));
        let resources=binary.parent().unwrap().parent().unwrap();
        let model=std::env::var("HSTUDIO_AUDIT_MODEL").expect("HSTUDIO_AUDIT_MODEL");
        let directory=std::env::temp_dir().join(format!("hstudio-memory-audit-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let port=std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let settings=Settings {runner_path:String::new(),api_port:port,device:"none".into(),gpu_layers:"0".into(),context_size:AUTO_CONTEXT,max_loaded_models:2,
            model_profiles:["active","cold"].into_iter().map(|alias|ModelProfile {id:alias.into(),name:alias.into(),api_alias:alias.into(),model_path:model.clone(),enabled:true,context_size:Some(AUTO_CONTEXT),..Default::default()}).collect(),..Default::default()};
        let mut runner=Runner::default();runner.start(&settings,&directory,resources).unwrap();runner.wait_catalog_ready(&settings).unwrap();
        let api=runner.api_server.clone().unwrap();let backend=runner.backend_endpoint.clone().unwrap();
        let client=reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(120)).build().unwrap();
        let endpoint=format!("http://127.0.0.1:{port}");
        // Seed native min/max reports for both profiles. First-use unknown
        // allocations deliberately cannot prove co-residency in host RAM.
        for alias in ["cold","active"] {
            let warm=client.post(format!("{endpoint}/completion")).json(&json!({"model":alias,"prompt":"Hello","n_predict":1})).send().await.unwrap();
            let status=warm.status();let body=warm.text().await.unwrap();assert!(status.is_success(),"{body}");
        }
        let models:Value=client.get(format!("{backend}/models")).send().await.unwrap().json().await.unwrap();
        if models["data"].as_array().unwrap().iter().any(|r|r["id"]=="cold"&&r["status"]["value"]=="loaded") {
            assert!(client.post(format!("{backend}/models/unload")).json(&json!({"model":"cold"})).send().await.unwrap().status().is_success());
            crate::model_api::wait_until_unloaded(&client,&backend,"cold",tokio::time::Instant::now()+Duration::from_secs(5)).await.unwrap();
        }
        let catalog:Value=client.get(format!("{backend}/models")).send().await.unwrap().json().await.unwrap();
        let before=catalog["data"].as_array().unwrap().iter().find(|r|r["id"]=="active").unwrap()["status"]["args"].clone();
        assert!(before.is_array());
        // Force only the cold target to need refresh, then race an unrelated
        // label-only catalog edit against that refresh under the shared lock.
        let path=directory.join("models.ini");
        let old=std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path,replace_section_value(&old,"cold","fit-target","1").unwrap()).unwrap();
        let loading_api=api.clone();let loading_backend=backend.clone();
        let cold=tokio::spawn(async move {loading_api.acquire_model_load(&loading_backend,"cold").await});
        let mut next=settings.clone();next.model_profiles[0].name="Renamed active".into();
        runner.reconfigure_settings(&settings,&next,&directory,resources,true).unwrap();
        drop(cold.await.unwrap().unwrap());
        let current=std::fs::read_to_string(&path).unwrap();
        assert!(!current.contains("[cold]\nfit-target = 1\n"));
        let catalog:Value=client.get(format!("{backend}/models")).send().await.unwrap().json().await.unwrap();
        let active=catalog["data"].as_array().unwrap().iter().find(|r|r["id"]=="active").unwrap();
        assert_eq!(active["status"]["value"],"loaded");assert_eq!(active["status"]["args"],before);
        let generation = client.post(format!("{endpoint}/completion"))
            .json(&json!({"model":"active","prompt":"Count from 1 to 100:","n_predict":32,"ignore_eos":true,"stream":true}))
            .send().await.unwrap();
        assert!(generation.status().is_success());
        let body = generation.text().await.unwrap();
        assert!(body.contains(r#""stop":true"#), "{body}");
        assert!(client.get(format!("{endpoint}/health")).send().await.unwrap().status().is_success());
        assert!(runner.running());
        runner.stop().unwrap();drop(api);std::fs::remove_dir_all(directory).unwrap();
    }
}
