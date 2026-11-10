//! Resolve usable dynamic backends, with CPU fallback for static Vulkan builds.
//! Enumeration is followed by isolated synthetic GPU verification. It never
//! opens a user's model, adopts a provider, or changes the exposed catalog.
#[path = "runtime_workload_probe.rs"]
mod workload;
#[path = "runtime_vulkan_policy.rs"]
mod vulkan_policy;
pub(crate) use vulkan_policy::ensure_vulkan_policy;
use crate::settings::Settings;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Selection {
    pub binary: PathBuf,
    pub warning: Option<String>,
    pub report: Option<RuntimeDevices>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RuntimeDevice {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) backend: String,
    pub(super) vendor: String,
    pub(super) memory_kind: String,
    pub(super) total_memory_mib: u64,
    pub(super) free_memory_mib: Option<u64>,
    /// Backend-scoped identity; never an enumeration ordinal.
    pub(super) identity: Option<String>,
    /// Same PCI identity correlates one physical GPU across different backends.
    pub(super) hardware_id: Option<String>,
    pub(super) verification: String,
    pub(super) verification_error: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeDevices {
    pub(super) devices: Vec<RuntimeDevice>,
    pub(super) warning: Option<String>,
    pub(super) recommended: RuntimeRecommendation,
    pub(super) capabilities: RuntimeCapabilities,
}
impl RuntimeDevices {
    pub(crate) fn has_verified_backend(&self, backend: &str) -> bool {
        self.devices.iter().any(|device|device.backend == backend && device.verification == "verified")
    }
    pub(crate) fn backend_verification(&self, backend: &str) -> Result<bool,String> {
        let devices=self.devices.iter().filter(|device|device.backend == backend).collect::<Vec<_>>();
        if devices.iter().any(|device|device.verification == "verified") { return Ok(true); }
        if devices.iter().any(|device|device.verification != "failed") { return Ok(false); }
        if let Some(device)=devices.first() {
            return Err(device.verification_error.clone().unwrap_or_else(||"GPU workload verification failed".into()));
        }
        Ok(false)
    }
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeRecommendation {
    pub backend: String,
    pub device_ids: Vec<String>,
    pub name: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeCapabilities {
    pub vulkan_memory_workaround: bool,
    pub cuda_larger_launch_queues: bool,
}

// Enumerate the selected inference runtime, not the OS's display adapters.
// This also handles custom builds with CUDA/HIP/SYCL without a vendor whitelist.
pub(crate) fn devices(settings: &Settings, resources: &Path) -> Result<RuntimeDevices, String> {
    #[cfg(windows)]
    suppress_runtime_error_dialogs();
    let selection = select(crate::runner::resolve_binary(settings, resources)?, settings,
    )?;
    if let Some(mut report) = selection.report {
        if let Some(warning) = selection.warning {
            report.warning = Some(report.warning.map_or(warning.clone(), |existing|format!("{warning} {existing}")));
        }
        return Ok(report);
    }
    let (status, output) = probe(&selection.binary, settings)?;
    if !status.success() {
        return Err(format!("Cannot read inference devices: {}", diagnostic(status, &output)));
    }
    let mut report = verified_report(&selection.binary, settings, parse_devices(&output)?, selection.warning, None);
    if !settings.runner_path.is_empty() {
        // Custom engines own their Auto policy; enumeration still provides
        // explicit device choices without mislabelling the engine's default.
        report.recommended = RuntimeRecommendation {backend: "other".into(), device_ids: vec![], name: "Runtime default".into(),
        };
    }
    Ok(report)
}

pub(crate) fn parse_devices(output: &str) -> Result<Vec<RuntimeDevice>, String> {
    let (_, report) = output.split_once("Available devices:")
        .ok_or("The inference runtime returned an unrecognized device report")?;
    let mut devices = Vec::<RuntimeDevice>::new();
    for line in report.lines() {
        // Driver logs are collected after stdout too. Only accept actual CLI
        // records, not e.g. "ggml_vulkan: Found 2 Vulkan devices" diagnostics.
        let Some((id, description)) = line.strip_prefix("  ").and_then(|line| line.split_once(':')) else { continue; };
        if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
            continue;
        }
        let description = description.trim();
        let Some((name, memory)) = description.rsplit_once(" (") else { continue; };
        let Some((total, free)) = memory.strip_suffix(" MiB free)").and_then(|memory| memory.split_once(" MiB, ")) else { continue; };
        if total.parse::<u64>().is_err() || free.parse::<u64>().is_err() { continue; }
        let name = name.trim();
        if !name.is_empty() && !devices.iter().any(|device| device.id == id) {
            devices.push(RuntimeDevice {id: id.into(), name: name.chars().take(256).collect(),
                backend: "other".into(), vendor: "other".into(), memory_kind: "unknown".into(), total_memory_mib: total.parse().unwrap_or(0), free_memory_mib: free.parse().ok(),
                ..Default::default()
            });
        }
    }
    if devices.is_empty() && !report.lines().any(|line| line.trim() == "(none)") {
        return Err("The inference runtime returned an unrecognized device report".into());
    }
    Ok(devices)
}

#[cfg(test)]
mod device_tests {
    use super::*;
    #[test]
    fn enumeration_accepts_backend_ids_without_inventing_hardware() {
        let output = "driver diagnostics\nAvailable devices:\n  MTL0: Apple M1 Max (12124 MiB, 12000 MiB free)\n  BLAS: Accelerate (0 MiB, 0 MiB free)\n  Vulkan0: AMD Radeon RX 6800 XT (RADV NAVI21) (24576 MiB, 22000 MiB free)\n  CUDA0: NVIDIA GPU (100 MiB, 90 MiB free)\n  ROCm0: AMD GPU (100 MiB, 90 MiB free)\n  SYCL0: Intel Arc (100 MiB, 90 MiB free)\n  CUDA0: duplicate (100 MiB, 90 MiB free)\nggml_vulkan: Found 2 Vulkan devices\n  warning: diagnostic\nnot a device: diagnostic";
        let devices = parse_devices(output).unwrap();
        assert_eq!(devices.len(), 6);
        assert_eq!(devices[0].id, "MTL0");
        assert_eq!(devices[0].free_memory_mib, Some(12000));
        assert_eq!(devices[0].name, "Apple M1 Max");
        assert_eq!(devices[2].name, "AMD Radeon RX 6800 XT (RADV NAVI21)");
        assert_eq!(devices[5].id, "SYCL0");
        assert!(parse_devices("Available devices:\n  (none)\n").unwrap().is_empty());
        assert!(parse_devices("driver failed").is_err());
        assert!(parse_devices("Available devices:\nunrecognized report").is_err());
    }
    #[test]
    fn physical_gpu_choices_survive_reordering_and_missing_devices_never_substitute() {
        let mut devices = parse_devices("Available devices:\n  CUDA0: second (8000 MiB, 7000 MiB free)\n  CUDA1: first (8000 MiB, 7000 MiB free)\n").unwrap();
        devices[0].identity=Some("cuda:pci:0000:04:00.0".into());
        devices[1].identity=Some("cuda:pci:0000:03:00.0".into());
        devices[0].hardware_id=Some("pci:0000:04:00.0".into());
        devices[1].hardware_id=Some("pci:0000:03:00.0".into());
        devices[1].verification="inconclusive".into();
        let report=super::super::runtime_device_policy::report(devices,None);
        let identity=vec!["cuda:pci:0000:03:00.0".into()];
        assert_eq!(resolve_device_identities("CUDA0",&identity,&report).unwrap(),"CUDA1");
        assert!(resolve_device_identities("CUDA0",&["cuda:pci:0000:05:00.0".into()],&report).is_err());
        let mut settings=Settings{device:"CUDA0".into(),device_identities:identity.clone(),model_profiles:vec![crate::settings::ModelProfile{device:Some("CUDA0".into()),device_identities:identity.clone(),draft:Some(crate::settings::DraftProfile{device:Some("CUDA0".into()),device_identities:identity,..Default::default()}),..Default::default()}],..Default::default()};
        let resolved=resolve_settings_devices(&settings,&report).unwrap();
        assert_eq!(resolved.device,"CUDA1");assert_eq!(resolved.model_profiles[0].device.as_deref(),Some("CUDA1"));assert_eq!(resolved.model_profiles[0].draft.as_ref().unwrap().device.as_deref(),Some("CUDA1"));
        assert_eq!(settings.device,"CUDA0","Persisted settings are never rewritten during a read/start");
        settings.device="".into();assert_eq!(resolve_settings_devices(&settings,&report).unwrap().device,"");
    }
    #[test]
    fn cuda_variant_requires_the_driver_and_every_gpu_to_match() {
        use crate::cuda_compat::{CudaCompatibility, CudaDeviceCompatibility};
        let variants: Vec<CudaVariant> = serde_json::from_value(serde_json::json!([
            {"version":"12.4","directory":"cuda/12","library":"cuda/12/ggml-cuda.dll","minimumDriverApi":12040,"minCompute":[5,0],"maxComputeMajor":9},
            {"version":"13.4","directory":"cuda/13","library":"cuda/13/ggml-cuda.dll","minimumDriverApi":13040,"minCompute":[7,5]}
        ])).unwrap();
        let mut c=CudaCompatibility{driver_version:13040,devices:vec![CudaDeviceCompatibility{name:"NVIDIA".into(),compute_major:8,compute_minor:6,
            }],
        };
        assert_eq!(compatible_cuda(&variants,&c).unwrap().version,"13.4");
        c.devices[0].compute_major=6;c.devices[0].compute_minor=1;
        assert_eq!(compatible_cuda(&variants,&c).unwrap().version,"12.4");
        c.devices.push(CudaDeviceCompatibility{name:"NVIDIA".into(),compute_major:12,compute_minor:0,
        });
        assert!(compatible_cuda(&variants,&c).is_none(),"Mixed old and new cards cannot silently use an incompatible module");
        c.devices.remove(0);c.driver_version=13000;
        assert!(compatible_cuda(&variants,&c).is_none(),"PTX compatibility is not inferred from a major version alone");
        c.driver_version=13040;assert_eq!(compatible_cuda(&variants,&c).unwrap().version,"13.4");
        c.devices.clear();assert!(compatible_cuda(&variants,&c).is_none());
    }
}

pub(crate) fn select(primary: PathBuf, settings: &Settings) -> Result<Selection, String> {
    // User overrides are intentional, and are never replaced by an app binary.
    if !settings.runner_path.is_empty() {
        return Ok(Selection {binary: primary, warning: None, report: None,
        });
    }
    let Some(directory) = primary.parent() else {
        return Ok(Selection {
            binary: primary,
            warning: None,
            report: None,
        });
    };
    let manifest = directory.join("runtime-manifest.json");
    let value: serde_json::Value = match fs::read(manifest) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid bundled runtime manifest: {e}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Selection {
                binary: primary,
                warning: None,
                report: None,
            });
        }
        Err(error) => return Err(format!("Cannot read bundled runtime manifest: {error}")),
    };
    if value["backend"] == "dynamic" || value["backend"] == "metal" {
        #[cfg(windows)]
        suppress_runtime_error_dialogs();
        let (status, output) = probe(&primary, settings)?;
        if !status.success() {
            return Err(format!("The bundled runtime could not enumerate devices: {}", diagnostic(status, &output)));
        }
        let report = verified_report(&primary, settings, parse_devices(&output)?, None, None);
        let warning = (report.recommended.backend == "cpu").then(|| "No verified compatible GPU device is available. Using CPU inference.".to_owned());
        return Ok(Selection {binary:primary, warning, report:Some(report),
        });
    }
    if value["backend"] != "vulkan" {
        return Ok(Selection {
            binary: primary,
            warning: None,
            report: None,
        });
    }
    let fallback_name = if cfg!(windows) {
        "cpu/llama-server.exe"
    } else {
        "cpu/llama-server"
    };
    let fallback = directory.join(fallback_name);
    if value["fallback"]["backend"] != "cpu"
        || value["fallback"]["executable"] != fallback_name
        || !fallback.is_file()
    {
        return Err("The bundled Vulkan runtime is missing its CPU fallback. Rebuild the source runtime or reinstall the app.".into());
    }
    #[cfg(windows)]
    suppress_runtime_error_dialogs();
    let (status, output) = probe(&primary, settings)?;
    let reason = fallback_reason(status, &output)?;
    let Some(reason) = reason else {
        let report = parse_devices(&output).ok().map(|devices| verified_report(&primary, settings, devices, None, None));
        return Ok(Selection {
            binary: primary,
            warning: None,
            report,
        });
    };
    // Verify the fallback itself starts; never hide an unrelated damaged install.
    let (cpu_status, cpu_output) = probe(&fallback, settings)?;
    if !cpu_status.success() || !cpu_output.contains("Available devices:") {
        return Err(format!(
            "{reason}. The bundled CPU runtime also failed: {}",
            diagnostic(cpu_status, &cpu_output)
        ));
    }
    Ok(Selection {
        binary: fallback,
        warning: Some(format!("{reason}. Using the bundled CPU runtime; inference may be slower. GPU acceleration requires a compatible GPU and graphics driver.")),
        report: parse_devices(&cpu_output).ok().map(|devices| super::runtime_device_policy::report(devices, None)),
    })
}

pub(crate) fn verified_report(binary: &Path, settings: &Settings, devices: Vec<RuntimeDevice>, warning: Option<String>, cancel: Option<&std::sync::atomic::AtomicBool>) -> RuntimeDevices {
    let mut report = super::runtime_device_policy::report(devices, warning);
    // The synthetic fixture and log protocol are pinned to our own engine.
    // A custom engine remains an intentional user override, never a claimed
    // verified binary based on guesses about its CLI or native ABI.
    if !settings.runner_path.is_empty() { return report; }
    let mut failures = Vec::new();
    // The owner IPC budget also includes ordinary enumeration/driver startup.
    // Bound all synthetic checks together rather than multiplying it per GPU.
    let deadline = Instant::now() + Duration::from_secs(60);
    for device in &mut report.devices {
        if matches!(device.backend.as_str(), "cpu" | "other") { device.verification = "enumerated".into(); continue; }
        match workload::verify(binary, &device.id, settings, cancel, deadline) {
            Ok(verified) => {
                device.verification = match &verified.error {None=>"verified",Some(error) if workload::conclusively_incompatible(error)=>"failed",Some(_)=>"inconclusive"}.into();
                device.verification_error = verified.error;
                if let Some(pci) = verified.pci_bus_id {
                    device.hardware_id = Some(format!("pci:{pci}"));
                    device.identity = Some(format!("{}:pci:{pci}",device.backend));
                }
                if device.verification == "failed" { failures.push(format!("{} ({})",device.name,device.id)); }
            }
            Err(error) => {
                device.verification = if workload::conclusively_incompatible(&error) { "failed" } else { "inconclusive" }.into();
                device.verification_error = Some(error);
                if device.verification == "failed" { failures.push(format!("{} ({})",device.name,device.id)); }
            }
        }
    }
    // PCI identifies a physical adapter, not necessarily a unique logical
    // partition (e.g. multiple compute instances). Do not persist ambiguous
    // per-backend identities when the pinned engine exposes no instance UUID.
    let mut counts = std::collections::HashMap::<String,usize>::new();
    for identity in report.devices.iter().filter_map(|device|device.identity.as_ref()) { *counts.entry(identity.clone()).or_default() += 1; }
    for device in &mut report.devices {
        if device.identity.as_ref().is_some_and(|identity|counts.get(identity).is_some_and(|count|*count>1)) { device.identity=None; }
    }
    let mut report = super::runtime_device_policy::report(report.devices, report.warning);
    if !failures.is_empty() {
        let warning = format!("GPU verification failed for {}. These devices will not be selected automatically.", failures.join(", "));
        report.warning = Some(report.warning.map_or(warning.clone(), |previous|format!("{previous} {warning}")));
    }
    report
}

/// Resolve persistent hardware choices into the engine's current ordinals.
/// Legacy/no-identity choices keep their literal CLI value; Auto is unchanged.
pub(crate) fn resolve_device_identities(value: &str, identities: &[String], report: &RuntimeDevices) -> Result<String, String> {
    if value.is_empty() || value == "none" { return Ok(value.into()); }
    if identities.is_empty() {
        for id in value.split(',').map(str::trim) {
            if let Some(device) = report.devices.iter().find(|device|device.id == id && device.verification == "failed") {
                return Err(format!("GPU verification failed for {}. Select another device or Auto in the provider/profile settings.",device.name));
            }
        }
        return Ok(value.into());
    }
    let mut ids = Vec::new();
    for identity in identities {
        let matching = report.devices.iter().filter(|device|device.identity.as_ref() == Some(identity)).collect::<Vec<_>>();
        if matching.len() != 1 { return Err("A selected GPU is no longer available. Select another device or Auto in the provider/profile settings.".into()); }
        if matching[0].verification == "failed" { return Err(format!("GPU verification failed for {}. Select another device or Auto in the provider/profile settings.",matching[0].name)); }
        ids.push(matching[0].id.clone());
    }
    Ok(ids.join(","))
}

pub(crate) fn resolve_settings_devices(settings: &Settings, report: &RuntimeDevices) -> Result<Settings, String> {
    let mut resolved = settings.clone();
    resolved.device = resolve_device_identities(&settings.device,&settings.device_identities,report)?;
    for profile in &mut resolved.model_profiles {
        if !profile.enabled { continue; }
        if let Some(device) = &profile.device { profile.device = Some(resolve_device_identities(device,&profile.device_identities,report)?); }
        if let Some(draft) = profile.active_draft_mut().filter(|draft| !draft.embedded) {
            if let Some(device) = &draft.device { draft.device = Some(resolve_device_identities(device,&draft.device_identities,report)?); }
        }
    }
    Ok(resolved)
}

fn fallback_reason(status: ExitStatus, output: &str) -> Result<Option<&'static str>, String> {
    if status.success() {
        let Some((_, devices)) = output.split_once("Available devices:") else {
            return Err(format!(
                "The bundled GPU runtime returned an unrecognized device report: {}",
                diagnostic(status, output)
            ));
        };
        if devices.lines().any(|line| {
            line.trim().split_once(':').is_some_and(|(name, _)| {
                name.strip_prefix("Vulkan").is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit())
                })
            })
        }) {
            return Ok(None);
        }
        if devices.lines().any(|line| line.trim() == "(none)") {
            return Ok(Some("No compatible Vulkan device was found"));
        }
        return Err(format!(
            "The bundled GPU runtime returned an unrecognized device report: {}",
            diagnostic(status, output)
        ));
    }
    // Windows reports this before main() when a required DLL is unavailable.
    // Linux's dynamic loader reports the exact missing Vulkan SONAME on stderr.
    if status.code().is_some_and(|code| code as u32 == 0xC000_0135)
        || (status.code() == Some(127)
            && output.contains("error while loading shared libraries:")
            && output.contains("libvulkan.so"))
    {
        return Ok(Some(
            "A dependency required by the Vulkan runtime is unavailable",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if status.signal() == Some(libc::SIGILL) {
            return Ok(Some(
                "The optimized runtime uses instructions unavailable on this CPU",
            ));
        }
    }
    if status.code().is_some_and(|code| code as u32 == 0xC000_001D) {
        return Ok(Some(
            "The optimized runtime uses instructions unavailable on this CPU",
        ));
    }
    Err(format!(
        "The bundled GPU runtime could not enumerate devices: {}",
        diagnostic(status, output)
    ))
}

fn diagnostic(status: ExitStatus, output: &str) -> String {
    let output: String = output.trim().chars().take(2000).collect();
    if output.is_empty() {
        status.to_string()
    } else {
        format!("{status}: {output}")
    }
}

#[cfg(windows)]
fn suppress_runtime_error_dialogs() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
    };
    static MODE: std::sync::Once = std::sync::Once::new();
    // The subprocess must inherit a process error mode, not just a thread's
    // mode. Keep it as a process policy instead of racing a temporary global
    // change with other concurrent spawns. Preserve all existing mode bits.
    // Runtime failures are reported through the provider's logs and errors.
    MODE.call_once(|| unsafe {
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    });
}

/// First-time Windows DLL scans can serialize backend initialization. Keep the
/// probe bounded without rejecting a usable installation while Defender scans.
/// The caller retains its shorter ordinary budget on the other platforms.
pub(crate) fn device_probe_budget(ordinary: Duration) -> Duration {
    device_probe_budget_for_platform(ordinary, cfg!(windows))
}
fn device_probe_budget_for_platform(ordinary: Duration, windows: bool) -> Duration {
    if windows { ordinary.max(Duration::from_secs(90)) } else { ordinary }
}

fn probe_budget(manifest: Option<&serde_json::Value>) -> (Duration, bool) {
    let metal = manifest.is_some_and(|manifest| {
        manifest["backend"] == "metal"
        || manifest["backend"] == "dynamic"
            && manifest["backends"].as_array().is_some_and(|backends| backends.iter().any(|backend| backend == "metal"))
    });
    (device_probe_budget(Duration::from_secs(if metal { 90 } else { 15 })), metal)
}

fn probe(binary: &Path, settings: &Settings) -> Result<(ExitStatus, String), String> {
    // Embedded Metal libraries contain shader source. Even device enumeration
    // compiles that source on first use, before a model is opened.
    let manifest = binary.parent().map(|path| path.join("runtime-manifest.json"))
        .filter(|path| {
            fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 256 * 1024)
        })
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let (budget, metal) = probe_budget(manifest.as_ref());
    probe_with_budget(binary, settings, budget, metal)
}

fn probe_with_budget(binary: &Path, settings: &Settings, budget: Duration, metal: bool,
) -> Result<(ExitStatus, String), String> {
    let mut command = Command::new(binary);
    command
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_environment(&mut command, binary, settings)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot check bundled runtime {}: {e}", binary.display()))?;
    // Read both streams concurrently so a verbose driver cannot deadlock startup.
    fn collect(stream: impl Read + Send + 'static) -> thread::JoinHandle<String> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.take(64 * 1024).read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    }
    let stdout = collect(child.stdout.take().unwrap());
    let stderr = collect(child.stderr.take().unwrap());
    let status = wait_for_probe(&mut child, budget, metal)?;
    let output = format!(
        "{}\n{}",
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default()
    );
    Ok((status, output))
}

fn wait_for_probe(child: &mut std::process::Child, budget: Duration, metal: bool,
) -> Result<ExitStatus, String> {
    let deadline = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(e) => format!("Cannot check bundled GPU runtime: {e}"),
                    _ if metal => "The Metal device check timed out while preparing shader libraries. First-time initialization can take longer; try starting the provider again.".into(),
                    _ => "The bundled runtime's device check timed out. Check the graphics driver and try again.".into(),
                });
            }
        }
    }
}

pub(crate) fn configure_environment(
    command: &mut Command,
    binary: &Path,
    settings: &Settings,
) -> Result<(), String> {
    super::runtime_device_policy::configure_vulkan_workaround(command, settings.vulkan_memory_workaround);
    command.env_remove("CUDA_SCALE_LAUNCH_QUEUES");
    command.env_remove("GGML_BACKEND_PATH");
    let Some(directory) = binary.parent() else {
        return Ok(());
    };
    // Dynamic ggml backends also search the current directory. Never allow a
    // repository or an agent's project to become an implicit native-code source.
    command.current_dir(directory);
    let cuda = selected_cuda_variant(directory);
    if let Some((_, library)) = &cuda {command.env("GGML_BACKEND_PATH", library);}
    #[cfg(target_os = "linux")]
    let (variable, mut paths) = (
        "LD_LIBRARY_PATH",
        vec![directory.to_path_buf(), directory.join("lib")],
    );
    #[cfg(target_os = "macos")]
    let (variable, mut paths) = (
        "DYLD_LIBRARY_PATH",
        vec![directory.to_path_buf(), directory.join("lib")],
    );
    #[cfg(windows)]
    let (variable, mut paths) = ("PATH", vec![directory.to_path_buf()]);
    if let Some((directory, _)) = cuda {paths.insert(0, directory);}
    paths.extend(std::env::split_paths(
        &std::env::var_os(variable).unwrap_or_default(),
    ));
    command.env(
        variable,
        std::env::join_paths(paths).map_err(|e| e.to_string())?,
    );
    Ok(())
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CudaVariant {
    version: String,
    directory: String,
    library: String,
    minimum_driver_api: u32,
    min_compute: [u32;2],
    max_compute_major: Option<u32>,
}
fn safe_runtime_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let path = Path::new(relative);
    if path.as_os_str().is_empty() || path.components().any(|part| !matches!(part,std::path::Component::Normal(_))) {return None;}
    let root = root.canonicalize().ok()?;
    let path = root.join(path).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}
fn compatible_cuda<'a>(variants: &'a [CudaVariant], compatibility: &crate::cuda_compat::CudaCompatibility,
) -> Option<&'a CudaVariant> {
    variants.iter().filter(|variant| {
            compatibility.driver_version >= variant.minimum_driver_api
        && !compatibility.devices.is_empty() && compatibility.devices.iter().all(|device| {
            [device.compute_major,device.compute_minor] >= variant.min_compute
                && variant.max_compute_major.is_none_or(|maximum| device.compute_major <= maximum)
        })
        })
        .max_by_key(|variant| {
            variant.version.split('.').map(|part|part.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>()
        })
}
fn selected_cuda_variant(root: &Path) -> Option<(PathBuf,PathBuf)> {
    let metadata = fs::metadata(root.join("runtime-manifest.json")).ok()?;
    if metadata.len() > 256*1024 {return None;}
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(root.join("runtime-manifest.json")).ok()?).ok()?;
    let variants: Vec<CudaVariant> = serde_json::from_value(manifest["cudaVariants"].clone()).ok()?;
    let compatible = crate::cuda_compat::query()?;
    let variant = compatible_cuda(&variants,&compatible)?;
    let directory = safe_runtime_file(root,&variant.directory)?;
    let library = safe_runtime_file(root,&variant.library)?;
    (directory.is_dir() && library.is_file() && library.starts_with(&directory)
        && manifest["files"].get(&variant.library).is_some()).then_some((directory,library))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metal_and_windows_receive_their_initialization_budgets() {
        use serde_json::json;
        for manifest in [json!({"backend":"metal"}), json!({"backend":"dynamic","backends":["cpu","metal"]}),
        ] {
            assert_eq!(probe_budget(Some(&manifest)), (Duration::from_secs(90), true));
        }
        for manifest in [json!({"backend":"cpu"}), json!({"backend":"vulkan"}), json!({"backend":"dynamic","backends":["cpu","vulkan","cuda","hip","sycl"]}), json!({"backend":"dynamic"}), json!({"backend":"cpu","backends":["metal"]}), json!({"backend":"metal-like"}),
        ] {
            assert_eq!(probe_budget(Some(&manifest)), (device_probe_budget(Duration::from_secs(15)), false));
        }
        assert_eq!(probe_budget(None), (device_probe_budget(Duration::from_secs(15)), false));
    }
    #[test]
    fn windows_budget_covers_first_dll_scan_without_shortening_longer_budgets() {
        for seconds in [15, 20] {
            assert_eq!(device_probe_budget_for_platform(Duration::from_secs(seconds), true), Duration::from_secs(90));
            assert_eq!(device_probe_budget_for_platform(Duration::from_secs(seconds), false), Duration::from_secs(seconds));
        }
        assert_eq!(device_probe_budget_for_platform(Duration::from_secs(120), true), Duration::from_secs(120));
    }
    #[cfg(unix)]
    #[test]
    fn timed_out_device_probe_is_bounded_reaped_and_reports_metal_initialization() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let before = Instant::now();
        let error = wait_for_probe(&mut child, Duration::from_millis(80), true).unwrap_err();
        assert!(before.elapsed() < Duration::from_secs(3), "The timed-out child must not keep startup blocked");
        assert!(error.contains("Metal") && error.contains("shader libraries"));
        assert!(!error.contains("graphics driver"));
        assert!(pid > 1 && pid != std::process::id() as i32);
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "The probe must be reaped, not left running or as a zombie");
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        assert!(wait_for_probe(&mut child, Duration::from_secs(2), true).unwrap().success());
    }
    #[cfg(unix)]
    fn exit(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }
    #[cfg(windows)]
    fn exit(code: i32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code as u32)
    }
    #[test]
    fn device_report_preserves_acceleration_and_does_not_hide_unrelated_failures() {
        assert!(fallback_reason(
            exit(0),
            "Available devices:\n  Vulkan0: AMD Radeon (24000 MiB, 23000 MiB free)\n"
        )
        .unwrap()
        .is_none());
        assert!(fallback_reason(exit(0), "Available devices:\n  (none)\n")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0), "unexpected report").is_err());
        assert!(fallback_reason(exit(1), "invalid option").is_err());
        assert!(fallback_reason(
            exit(127),
            "error while loading shared libraries: libssl.so: cannot open shared object file"
        )
        .is_err());
        assert!(fallback_reason(
            exit(127),
            "error while loading shared libraries: libvulkan.so.1: cannot open shared object file"
        )
        .unwrap()
        .is_some());
    }
    #[cfg(windows)]
    #[test]
    fn windows_missing_dll_and_unsupported_instructions_can_use_cpu() {
        assert!(fallback_reason(exit(0xC000_0135_u32 as i32), "")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0xC000_001D_u32 as i32), "")
            .unwrap()
            .is_some());
        assert!(fallback_reason(exit(0xC000_0005_u32 as i32), "").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn bundled_cpu_is_selected_and_checked_before_starting_a_model() {
        use std::os::unix::fs::PermissionsExt;
        let directory =
            std::env::temp_dir().join(format!("ld-runtime-selection-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(directory.join("cpu")).unwrap();
        let primary = directory.join("llama-server");
        let cpu = directory.join("cpu/llama-server");
        fs::write(
            &primary,
            "#!/bin/sh\nprintf 'Available devices:\\n  (none)\\n'\n",
        )
        .unwrap();
        fs::write(
            &cpu,
            "#!/bin/sh\nprintf 'Available devices:\\n  (none)\\n'\n",
        )
        .unwrap();
        for binary in [&primary, &cpu] {
            fs::set_permissions(binary, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            directory.join("runtime-manifest.json"),
            r#"{"backend":"vulkan","fallback":{"backend":"cpu","executable":"cpu/llama-server"}}"#,
        )
        .unwrap();
        let selection = select(primary.clone(), &Settings::default()).unwrap();
        assert_eq!(selection.binary, cpu);
        assert!(selection
            .warning
            .unwrap()
            .contains("Using the bundled CPU runtime"));
        let explicit = Settings {
            runner_path: primary.to_string_lossy().into(),
            ..Default::default()
        };
        let selected = select(primary.clone(), &explicit).unwrap();
        assert_eq!(selected.binary, primary);
        assert!(selected.report.is_none());
        fs::write(&cpu, "#!/bin/sh\nexit 2\n").unwrap();
        assert!(select(primary, &Settings::default())
            .err()
            .unwrap()
            .contains("CPU runtime also failed"));
        fs::remove_dir_all(directory).unwrap();
    }
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled dynamic Linux runtime"]
    async fn real_dynamic_runtime_keeps_cpu_when_vulkan_dependency_is_missing() {
        use sha2::{Digest,Sha256};
        let model=PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("Model required")).canonicalize().unwrap();
        let resources=std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
            .unwrap_or_else(||PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
        let source=resources.join("runtimes");
        let mut manifest:serde_json::Value=serde_json::from_slice(&fs::read(source.join("runtime-manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["backend"],"dynamic");
        let directory=std::env::temp_dir().join(format!("hstudio-dynamic-cpu-{}",uuid::Uuid::new_v4()));
        let copied_resources=directory.join("resources");let copied=copied_resources.join("runtimes");
        for name in manifest["files"].as_object().unwrap().keys() {
            let relative=Path::new(name);
            assert!(!relative.is_absolute()&&!relative.components().any(|part|matches!(part,std::path::Component::ParentDir)));
            let destination=copied.join(relative);fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::copy(source.join(relative),destination).unwrap();
        }
        // Change only this disposable module's DT_NEEDED string. The host GPU,
        // driver and original runtime remain untouched, but dlopen now fails.
        let module=copied.join("libggml-vulkan.so");let mut bytes=fs::read(&module).unwrap();
        let needle=b"libvulkan.so.1";let missing=b"libhsfail.so.1";assert_eq!(needle.len(),missing.len());
        let offsets:Vec<_>=bytes.windows(needle.len()).enumerate().filter_map(|(offset,window)|(window==needle).then_some(offset)).collect();
        assert!(!offsets.is_empty(),"Vulkan module must link its loader dynamically");
        for offset in offsets {bytes[offset..offset+needle.len()].copy_from_slice(missing);}
        fs::write(&module,&bytes).unwrap();let digest=format!("{:x}",Sha256::digest(&bytes));
        manifest["files"]["libggml-vulkan.so"]=serde_json::json!(digest);
        manifest["vulkanPolicy"]["sha256"]=serde_json::json!(digest);
        fs::write(copied.join("runtime-manifest.json"),serde_json::to_vec(&manifest).unwrap()).unwrap();
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let port=listener.local_addr().unwrap().port();drop(listener);
        let settings=Settings {api_port:port,context_size:512,gpu_layers:"auto".into(),
            download_directory:directory.join("downloads").to_string_lossy().into_owned(),
            model_directories:vec![model.parent().unwrap().to_string_lossy().into_owned()],
            model_profiles:vec![crate::settings::ModelProfile {id:"cpu".into(),api_alias:"cpu".into(),model_path:model.to_string_lossy().into_owned(),..Default::default()}],..Default::default()};
        let selected=select(copied.join("llama-server"),&settings).unwrap();
        assert_eq!(selected.report.unwrap().recommended.backend,"cpu");
        let data=directory.join("data");fs::create_dir_all(&data).unwrap();crate::settings::save(&data.join("settings.json"),&settings).unwrap();
        struct Fixture {core:crate::CoreState,directory:PathBuf}
        impl Drop for Fixture {fn drop(&mut self){let _=self.core.stop_runner();let _=fs::remove_dir_all(&self.directory);}}
        let fixture=Fixture{core:crate::CoreState::new(data,copied_resources).unwrap(),directory};
        fixture.core.start_runner().unwrap();let endpoint=fixture.core.endpoint().unwrap();
        let client=reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(30)).build().unwrap();
        tokio::time::timeout(Duration::from_secs(30),async {loop {
            if client.get(format!("{endpoint}/health")).send().await.is_ok_and(|response|response.status().is_success()){break;}
            tokio::time::sleep(Duration::from_millis(50)).await;
        }}).await.unwrap();
        let response=client.post(format!("{endpoint}/v1/chat/completions"))
            .json(&serde_json::json!({"model":"cpu","messages":[{"role":"user","content":"Hello"}],"max_tokens":2,"stream":false})).send().await.unwrap();
        let status=response.status();let output:serde_json::Value=response.json().await.unwrap();
        assert!(status.is_success(),"{status}: {output}");assert!(output["usage"]["completion_tokens"].as_u64().unwrap()>0);
        eprintln!("Dynamic CPU inference succeeded with an unavailable Vulkan loader: {}",output["usage"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "Requires H_STUDIO_CPU_SMOKE_RUNTIME and H_STUDIO_TEST_MODEL"]
    async fn real_inference_after_missing_vulkan_loader_uses_cpu_runtime() {
        use std::os::unix::fs::PermissionsExt;
        let cpu = PathBuf::from(
            std::env::var_os("H_STUDIO_CPU_SMOKE_RUNTIME").expect("CPU binary required"),
        )
        .canonicalize()
        .unwrap();
        let model =
            PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("Model required"))
                .canonicalize()
                .unwrap();
        let directory =
            std::env::temp_dir().join(format!("ld-real-cpu-fallback-{}", uuid::Uuid::new_v4()));
        let resources = directory.join("resources");
        let runtime = resources.join("runtimes");
        fs::create_dir_all(runtime.join("cpu")).unwrap();
        let primary = runtime.join("llama-server");
        let selected = runtime.join("cpu/llama-server");
        fs::write(&primary,"#!/bin/sh\necho 'error while loading shared libraries: libvulkan.so.1: cannot open shared object file' >&2\nexit 127\n").unwrap();
        fs::set_permissions(&primary, fs::Permissions::from_mode(0o755)).unwrap();
        fs::copy(&cpu, &selected).unwrap();
        fs::write(
            runtime.join("runtime-manifest.json"),
            r#"{"backend":"vulkan","fallback":{"backend":"cpu","executable":"cpu/llama-server"}}"#,
        )
        .unwrap();
        let data = directory.join("data");
        let state = crate::CoreState::new(data.clone(), resources).unwrap();
        struct Owned(crate::CoreState);
        impl Drop for Owned {
            fn drop(&mut self) {
                let _ = self.0.stop_runner();
            }
        }
        let owned = Owned(state.clone());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        state
            .persist_settings(Settings {
                api_port: port,
                context_size: 512,
                gpu_layers: "0".into(),
                download_directory: data.join("downloads").to_string_lossy().into(),
                model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
                model_profiles: vec![crate::settings::ModelProfile {
                    id: "cpu-smoke".into(),
                    api_alias: "cpu-smoke".into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
        state.start_runner().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !client
            .get(format!("{base}/health"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
        {
            assert!(Instant::now() < deadline, "CPU provider did not start");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let response=client.post(format!("{base}/v1/chat/completions")).json(&serde_json::json!({"model":"cpu-smoke","messages":[{"role":"user","content":"Say hello."}],"max_tokens":12,"temperature":0})).send().await.unwrap();
        assert!(response.status().is_success());
        let result: serde_json::Value = response.json().await.unwrap();
        assert!(result["usage"]["completion_tokens"].as_u64().unwrap() > 0);
        let snapshot = state.snapshot().await.unwrap();
        assert_eq!(
            snapshot["runner"]["runtimePath"].as_str(),
            selected.to_str()
        );
        assert!(snapshot["logs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["message"]
                .as_str()
                .is_some_and(|line| line.contains("Using the bundled CPU runtime"))));
        drop(owned);
        fs::remove_dir_all(directory).unwrap();
    }
}
