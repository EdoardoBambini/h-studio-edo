use serde_json::{json, Value};
use std::path::Path;
use sysinfo::{Disks, System};

pub fn sample(system: &mut System) -> Value {
    system.refresh_cpu_usage();
    system.refresh_memory();
    let disks = Disks::new_with_refreshed_list();
    let disk_data:Vec<_>=disks.list().iter().map(|d|json!({"name":d.name().to_string_lossy(),"mountPoint":d.mount_point().to_string_lossy(),"totalBytes":d.total_space(),"availableBytes":d.available_space()})).collect();
    let gpus = linux_gpus();
    let primary = gpus
        .iter()
        .max_by_key(|v| v["memoryTotalBytes"].as_u64().unwrap_or(0));
    json!({
        "cpuPercent":system.global_cpu_usage(),"cpuName":system.cpus().first().map(|c|c.brand()).unwrap_or("CPU"),
        "cpuThreads":system.cpus().len(),"memoryUsedBytes":system.used_memory(),"memoryTotalBytes":system.total_memory(),
        "gpuUtilizationPercent":primary.and_then(|v|v["utilizationPercent"].as_f64()),
        "vramUsedBytes":primary.and_then(|v|v["memoryUsedBytes"].as_u64()),
        "vramTotalBytes":primary.and_then(|v|v["memoryTotalBytes"].as_u64()),
        "gpus":gpus,"disks":disk_data,"hostname":System::host_name(),"os":System::name(),"osVersion":System::os_version(),
        "telemetryHost":"This computer","note":if cfg!(target_os="linux"){Value::Null}else{json!("GPU telemetry is unavailable on this platform; no estimated values are shown")}
    })
}
fn read_num(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}
fn linux_gpus() -> Vec<Value> {
    if !cfg!(target_os = "linux") {
        return vec![];
    }
    let entries = match std::fs::read_dir("/sys/class/drm") {
        Ok(e) => e,
        Err(_) => return vec![],
    };
    let mut gpus = vec![];
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if !n.starts_with("card") || !n[4..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let device = e.path().join("device");
        if !device.is_dir() {
            continue;
        }
        let vendor = std::fs::read_to_string(device.join("vendor"))
            .ok()
            .map(|v| v.trim().to_string());
        gpus.push(json!({"name":n,"vendor":vendor,"utilizationPercent":read_num(&device.join("gpu_busy_percent")),"memoryUsedBytes":read_num(&device.join("mem_info_vram_used")),"memoryTotalBytes":read_num(&device.join("mem_info_vram_total")),"temperatureCelsius":gpu_temp(&device)}));
    }
    gpus
}
fn gpu_temp(device: &Path) -> Option<f64> {
    for e in std::fs::read_dir(device.join("hwmon")).ok()?.flatten() {
        if let Some(v) = read_num(&e.path().join("temp1_input")) {
            return Some(v as f64 / 1000.0);
        }
    }
    None
}
