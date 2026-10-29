use serde_json::{json, Value};
use sysinfo::{Disks, System};

pub fn sample(system: &mut System) -> Value {
    system.refresh_cpu_usage();
    system.refresh_memory();
    let disks = Disks::new_with_refreshed_list();
    let disk_data:Vec<_>=disks.list().iter().map(|d|json!({"name":d.name().to_string_lossy(),"mountPoint":d.mount_point().to_string_lossy(),"totalBytes":d.total_space(),"availableBytes":d.available_space()})).collect();
    let samples = crate::gpu_memory::sample();
    let topology = crate::gpu_memory::topology(&samples);
    let gpus: Vec<_> = samples.iter().map(|gpu|json!({
        "id":gpu.id,"name":gpu.name,"memoryKind":gpu.memory_kind,
        "memoryTotalBytes":gpu.total_bytes,"memoryUsedBytes":gpu.used_bytes,
        "memoryAvailableBytes":gpu.available_bytes,"utilizationPercent":gpu.utilization_percent,
        "temperatureCelsius":gpu.temperature_celsius,"powerWatts":gpu.power_watts
    })).collect();
    let primary = gpus.iter().max_by_key(|v| {
        (
            v["memoryKind"] == "dedicated",
            v["memoryTotalBytes"].as_u64().unwrap_or(0),
        )
    });
    let available = crate::runner::system_available_memory(system);
    let total = system.total_memory();
    json!({
        "cpuPercent":system.global_cpu_usage(),"cpuName":system.cpus().first().map(|c|c.brand()).unwrap_or("CPU"),
        "cpuThreads":system.cpus().len(),"memoryUsedBytes":total.saturating_sub(available),"memoryTotalBytes":total,"memoryAvailableBytes":available,"memoryTopology":topology,
        "gpuUtilizationPercent":primary.and_then(|v|v["utilizationPercent"].as_f64()),
        "vramUsedBytes":primary.and_then(|v|v["memoryUsedBytes"].as_u64()),
        "vramTotalBytes":primary.and_then(|v|v["memoryTotalBytes"].as_u64()),
        "gpus":gpus,"disks":disk_data,"hostname":System::host_name(),"os":System::name(),"osVersion":System::os_version(),
        "telemetryHost":"This computer","note":Value::Null
    })
}
