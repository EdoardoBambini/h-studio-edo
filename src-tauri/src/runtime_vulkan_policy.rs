//! Forced Off is a native capability, not absence of the legacy force-On flag.
use super::RuntimeDevices;
use crate::settings::{Settings, VulkanMemoryWorkaround};
use std::{fs, io::Read, path::Path};
use sha2::{Digest, Sha256};

const FEATURE: &str = "auto-on-off-v1";

fn effective_device_routes(settings: &Settings) -> Vec<String> {
    let mut routes = Vec::new();
    for profile in settings.effective_profiles().iter().filter(|profile| profile.enabled) {
        let original = profile.device.as_deref().unwrap_or(&settings.device);
        let cpu_auto_context = crate::library::profile_uses_cpu_auto_context(profile, settings);
        // The preset pins only this main model to CPU for host-memory fitting.
        // An unused global GPU default cannot require a Vulkan capability.
        if !cpu_auto_context { routes.push(original.to_owned()); }
        if let Some(draft) = profile.active_draft().filter(|draft| !draft.embedded) {
            let inherited = if cpu_auto_context {
                // Mirror the draft's explicit restoration in the generated
                // preset, before the main model's CPU override is applied.
                profile.device.as_deref().filter(|device| !device.is_empty()).unwrap_or(&settings.device)
            } else { original };
            routes.push(draft.device.as_deref().filter(|device| !device.is_empty()).unwrap_or(inherited).to_owned());
        }
    }
    routes
}

fn uses_vulkan(settings: &Settings, report: Option<&RuntimeDevices>) -> bool {
    let selected = |value: &str| {
        if value.is_empty() {
            report.is_some_and(|report| report.recommended.backend == "vulkan"
                || report.recommended.backend == "other" && report.devices.iter().any(|d| d.backend == "vulkan"))
        } else {
            value.split(',').any(|id| id.trim().to_ascii_lowercase().starts_with("vulkan"))
        }
    };
    effective_device_routes(settings).iter().any(|device| selected(device))
}

pub(crate) fn ensure_vulkan_policy(binary: &Path, settings: &Settings, report: Option<&RuntimeDevices>) -> Result<(), String> {
    if settings.vulkan_memory_workaround != VulkanMemoryWorkaround::Off {
        return Ok(());
    }
    let owned_report;
    let needs_auto_report = effective_device_routes(settings).iter().any(|device| device.is_empty());
    let report = if report.is_none() && needs_auto_report {
        // Custom engines own Auto selection. Enumerate without inferring their
        // backend priority: any available Vulkan device may be selected later.
        let inspect = || -> Result<RuntimeDevices,String> {
            let (status,output)=super::probe(binary,settings)?;
            if !status.success() {return Err("Device inspection failed".into());}
            let devices=super::parse_devices(&output)?;
            let mut report=crate::runner::runtime_device_policy::report(devices,None);
            report.recommended.backend="other".into();
            Ok(report)
        };
        owned_report=inspect().map_err(|_| "Cannot verify whether this custom runtime can honor the Vulkan memory workaround Off setting. Select Auto or On, or use the hStudio Vulkan runtime.".to_owned())?;
        Some(&owned_report)
    } else {report};
    if !uses_vulkan(settings,report) {return Ok(());}
    let supported = binary.parent().and_then(|directory| {
        let file = directory.join("runtime-manifest.json");
        let metadata = fs::symlink_metadata(&file).ok()?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 512 * 1024 { return None; }
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        if manifest["features"]["vulkanMemoryPolicy"].as_str() != Some(FEATURE) { return None; }
        let module = if cfg!(windows) {"ggml-vulkan.dll"} else {"libggml-vulkan.so"};
        let filename = if manifest["backend"] == "vulkan" {binary.file_name()?.to_str()?} else {module};
        let expected = manifest["files"][filename].as_str()?;
        let full = directory.join(filename);
        let metadata = fs::symlink_metadata(&full).ok()?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 512 * 1024 * 1024 {return None;}
        let mut file = fs::File::open(full).ok()?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8;64*1024];
        let mut tail = Vec::new();
        let mut marker_found = false;
        const MARKER: &[u8] = b"HSTUDIO_VULKAN_MEMORY_WORKAROUND";
        loop {
            let count = file.read(&mut buffer).ok()?;
            if count == 0 {break;}
            hasher.update(&buffer[..count]);
            tail.extend_from_slice(&buffer[..count]);
            marker_found |= tail.windows(MARKER.len()).any(|window|window == MARKER);
            let retain = tail.len().saturating_sub(MARKER.len()-1);
            tail.drain(..retain);
        }
        (marker_found && format!("{:x}",hasher.finalize()) == expected).then_some(())
    }).is_some();
    if supported { Ok(()) } else {
        Err("This Vulkan runtime does not support forcing the memory workaround Off. Select Auto or On, or install the hStudio Vulkan runtime module.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DraftProfile, ModelProfile};
    #[test]
    fn engine_owned_auto_does_not_assume_vulkan_is_unused() {
        let mut settings=Settings {vulkan_memory_workaround:VulkanMemoryWorkaround::Off,model_profiles:vec![ModelProfile::default()],..Settings::default()};
        let mut report=crate::runner::runtime_device_policy::report(super::super::parse_devices("Available devices:\n  Vulkan0: Test GPU (8000 MiB, 7000 MiB free)\n").unwrap(),None);
        report.recommended.backend="other".into();
        assert!(uses_vulkan(&settings,Some(&report)));
        settings.device="CUDA0".into();
        assert!(!uses_vulkan(&settings,Some(&report)));
    }

    #[test]
    fn only_effective_vulkan_off_requires_native_support() {
        let directory = std::env::temp_dir().join(format!("hstudio-vulkan-policy-{}",uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let binary = directory.join("llama-server");
        let mut settings = Settings {device:"CUDA0".into(),vulkan_memory_workaround:VulkanMemoryWorkaround::Off,model_profiles:vec![ModelProfile::default()],..Settings::default()};
        assert!(ensure_vulkan_policy(&binary,&settings,None).is_ok());
        settings.device="Vulkan0".into();
        assert!(ensure_vulkan_policy(&binary,&settings,None).unwrap_err().contains("does not support"));
        for mode in [VulkanMemoryWorkaround::Auto,VulkanMemoryWorkaround::On] {
            settings.vulkan_memory_workaround=mode;
            assert!(ensure_vulkan_policy(&binary,&settings,None).is_ok());
        }
        settings.vulkan_memory_workaround=VulkanMemoryWorkaround::Off;
        let module = if cfg!(windows) {"ggml-vulkan.dll"} else {"libggml-vulkan.so"};
        let bytes = b"native HSTUDIO_VULKAN_MEMORY_WORKAROUND feature";
        fs::write(directory.join(module),bytes).unwrap();
        let manifest = serde_json::json!({"features":{"vulkanMemoryPolicy":FEATURE},"files":{module:format!("{:x}",Sha256::digest(bytes))}});
        fs::write(directory.join("runtime-manifest.json"),serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(ensure_vulkan_policy(&binary,&settings,None).is_ok());
        fs::remove_file(directory.join("runtime-manifest.json")).unwrap();
        settings.device="none".into();
        settings.model_profiles=vec![ModelProfile {enabled:true,device:Some("Vulkan0".into()),..ModelProfile::default()}];
        assert!(ensure_vulkan_policy(&binary,&settings,None).is_err());
        settings.model_profiles[0].enabled=false;
        assert!(ensure_vulkan_policy(&binary,&settings,None).is_ok());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn cpu_auto_mains_do_not_require_an_unused_global_vulkan_runtime() {
        let binary = Path::new("/nonexistent/hstudio-policy-fixture/llama-server");
        let mut settings = Settings {device:"Vulkan0".into(),gpu_layers:"0".into(),
            vulkan_memory_workaround:VulkanMemoryWorkaround::Off,model_profiles:vec![ModelProfile::default()],..Settings::default()};
        assert!(effective_device_routes(&settings).is_empty());
        assert!(ensure_vulkan_policy(binary,&settings,None).is_ok());
        settings.device.clear();
        assert!(ensure_vulkan_policy(binary,&settings,None).is_ok(),"CPU-only Auto must not probe an unused Auto GPU route");
        settings.device="Vulkan0".into();
        settings.model_profiles[0].enabled=false;
        assert!(ensure_vulkan_policy(binary,&settings,None).is_ok());
        settings.model_profiles.clear();
        assert!(ensure_vulkan_policy(binary,&settings,None).is_ok());
    }

    #[test]
    fn cpu_auto_main_preserves_the_original_gpu_draft_route() {
        let binary = Path::new("/nonexistent/hstudio-policy-fixture/llama-server");
        let mut settings = Settings {device:"Vulkan0".into(),gpu_layers:"0".into(),
            vulkan_memory_workaround:VulkanMemoryWorkaround::Off,
            model_profiles:vec![ModelProfile {draft:Some(DraftProfile::default()),..ModelProfile::default()}],..Settings::default()};
        assert_eq!(effective_device_routes(&settings),vec!["Vulkan0"]);
        assert!(ensure_vulkan_policy(binary,&settings,None).unwrap_err().contains("does not support"));
        settings.model_profiles[0].draft.as_mut().unwrap().device=Some("none".into());
        assert!(ensure_vulkan_policy(binary,&settings,None).is_ok());
        settings.model_profiles[0].draft.as_mut().unwrap().device=None;
        settings.device.clear();
        assert_eq!(effective_device_routes(&settings),vec![""]);
        assert!(ensure_vulkan_policy(binary,&settings,None).unwrap_err().contains("Cannot verify"),"An unknown inherited Auto draft must still inspect the runtime");
        settings.model_profiles[0].device=Some("Vulkan1".into());
        assert_eq!(effective_device_routes(&settings),vec!["Vulkan1"]);
        assert!(ensure_vulkan_policy(binary,&settings,None).unwrap_err().contains("does not support"));
    }
}
