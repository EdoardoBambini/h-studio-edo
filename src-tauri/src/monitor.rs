use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use sysinfo::{Disks, ProcessRefreshKind, ProcessesToUpdate, System};

const PROCESS_SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

/// The process refresh is deliberately cached: snapshots can arrive from both
/// the desktop and remote chat, while CPU deltas need a meaningful interval.
pub struct Monitor {
    system: System,
    last_process_sample: Option<Instant>,
    provider_pid: Option<u32>,
    identities: HashMap<u32, u64>,
    #[cfg(target_os = "macos")]
    cpu_baselines: HashMap<u32, u64>,
    app_cpu: Option<f64>,
    app_memory: Option<u64>,
    gpu_processes: crate::gpu_memory::ProcessSampler,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            system: System::new(),
            last_process_sample: None,
            provider_pid: None,
            identities: HashMap::new(),
            #[cfg(target_os = "macos")]
            cpu_baselines: HashMap::new(),
            app_cpu: None,
            app_memory: None,
            gpu_processes: crate::gpu_memory::ProcessSampler::default(),
        }
    }

    fn refresh_process_usage(&mut self, provider_pid: Option<u32>) {
        let now = Instant::now();
        if self.provider_pid == provider_pid
            && self
                .last_process_sample
                .is_some_and(|last| now.duration_since(last) < PROCESS_SAMPLE_INTERVAL)
        {
            return;
        }
        self.system.refresh_cpu_usage();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_memory().with_cpu(),
        );
        let processes: HashMap<u32, ProcessUsage> = self
            .system
            .processes()
            .iter()
            // Linux exposes user threads here too. They share their owner's
            // address space and must never be counted as separate processes.
            .filter(|(_, process)| process.thread_kind().is_none())
            .map(|(pid, process)| {
                (
                    pid.as_u32(),
                    ProcessUsage {
                        parent: process.parent().map(|parent| parent.as_u32()),
                        started: process.start_time(),
                        cpu: f64::from(process.cpu_usage()),
                    },
                )
            })
            .collect();
        let mut roots = vec![std::process::id()];
        roots.extend(provider_pid);
        let owned = owned_processes(&processes, &roots);
        #[cfg(not(target_os = "macos"))]
        let previous = &self.identities;
        #[cfg(target_os = "macos")]
        let previous = &self.cpu_baselines;
        self.app_cpu = process_cpu_percent(&processes, &owned, previous, self.system.cpus().len());
        // No RSS fallback: summing resident mappings can count a shared model
        // or library repeatedly. If the OS cannot attribute a process, keep the
        // total bar rather than draw a misleading System/hStudio split.
        self.app_memory = owned
            .iter()
            .try_fold(0u64, |total, pid| {
                crate::runner::attributed_process_memory(*pid)
                    .and_then(|bytes| total.checked_add(bytes))
            })
            .filter(|_| owned.contains(&std::process::id()));
        #[cfg(target_os = "macos")]
        {
            // sysinfo first creates the Darwin process record, then primes its
            // task-time delta on the following scan. That priming scan reports
            // zero even for a busy process. Keep it unknown until a stable
            // identity has completed both baselines, including newly spawned
            // model/helper processes during a later snapshot.
            self.cpu_baselines = owned
                .iter()
                .filter_map(|pid| {
                    let started = processes.get(pid)?.started;
                    (self.identities.get(pid) == Some(&started)).then_some((*pid, started))
                })
                .collect();
        }
        self.identities = owned
            .iter()
            .filter_map(|pid| processes.get(pid).map(|p| (*pid, p.started)))
            .collect();
        self.last_process_sample = Some(now);
        self.provider_pid = provider_pid;
    }
}

struct ProcessUsage {
    parent: Option<u32>,
    started: u64,
    cpu: f64,
}

fn owned_processes(processes: &HashMap<u32, ProcessUsage>, roots: &[u32]) -> HashSet<u32> {
    let mut owned: HashSet<u32> = roots
        .iter()
        .copied()
        .filter(|pid| processes.contains_key(pid))
        .collect();
    loop {
        let before = owned.len();
        for (pid, process) in processes {
            if process.parent.is_some_and(|parent| {
                owned.contains(&parent)
                // A reused PID must not adopt children older than itself.
                && processes.get(&parent).is_some_and(|p| p.started <= process.started)
            }) {
                owned.insert(*pid);
            }
        }
        if owned.len() == before {
            return owned;
        }
    }
}

fn process_cpu_percent(
    processes: &HashMap<u32, ProcessUsage>,
    owned: &HashSet<u32>,
    previous: &HashMap<u32, u64>,
    cpu_count: usize,
) -> Option<f64> {
    if cpu_count == 0 || owned.is_empty() {
        return None;
    }
    let cpu = owned.iter().try_fold(0.0, |total, pid| {
        let process = processes.get(pid)?;
        (previous.get(pid) == Some(&process.started)
            && process.cpu.is_finite()
            && process.cpu >= 0.0)
            .then_some(total + process.cpu)
    })?;
    // sysinfo process percentages count one fully occupied core as 100%; the
    // Home total instead uses 100% for all logical cores combined.
    Some(cpu / cpu_count as f64)
}

pub fn sample(monitor: &mut Monitor, provider_pid: Option<u32>) -> Value {
    monitor.refresh_process_usage(provider_pid);
    let system = &mut monitor.system;
    system.refresh_memory();
    let disks = Disks::new_with_refreshed_list();
    let disk_data:Vec<_>=disks.list().iter().map(|d|json!({"name":d.name().to_string_lossy(),"mountPoint":d.mount_point().to_string_lossy(),"totalBytes":d.total_space(),"availableBytes":d.available_space()})).collect();
    let samples = crate::gpu_memory::sample();
    let gpu_processes = monitor.gpu_processes.sample(&monitor.identities, &samples);
    let topology = crate::gpu_memory::topology(&samples);
    let gpus: Vec<_> = samples.iter().map(|gpu|json!({
        "id":gpu.id,"name":gpu.name,"memoryKind":gpu.memory_kind,
        "memoryTotalBytes":gpu.total_bytes,"memoryUsedBytes":gpu.used_bytes,
        "memoryAvailableBytes":gpu.available_bytes,"utilizationPercent":gpu.utilization_percent,
        "hstudioUsagePercent":gpu_processes.get(&gpu.id).and_then(|usage|usage.utilization_percent),
        "hstudioMemoryBytes":gpu_processes.get(&gpu.id).and_then(|usage|usage.memory_bytes),
        "hstudioMemoryAccounting":gpu_processes.get(&gpu.id).and_then(|usage|usage.memory_accounting),
        "temperatureCelsius":gpu.temperature_celsius,"powerWatts":gpu.power_watts,
        "allocationBudgetBytes":crate::gpu_memory::allocation_limits(&gpu.id).budget_bytes,
        "maxAllocationBytes":crate::gpu_memory::allocation_limits(&gpu.id).max_allocation_bytes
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
        "cpuPercent":system.global_cpu_usage(),"hstudioCpuPercent":monitor.app_cpu,
        "hstudioMemoryBytes":monitor.app_memory,
        "hstudioMemoryAccounting":if cfg!(target_os="linux") {"proportional"} else if cfg!(target_os="macos") {"footprint"} else {"private"},
        "cpuName":system.cpus().first().map(|c|c.brand()).unwrap_or("CPU"),
        "cpuThreads":system.cpus().len(),"memoryUsedBytes":total.saturating_sub(available),"memoryTotalBytes":total,"memoryAvailableBytes":available,"memoryTopology":topology,
        "gpuUtilizationPercent":primary.and_then(|v|v["utilizationPercent"].as_f64()),
        "vramUsedBytes":primary.and_then(|v|v["memoryUsedBytes"].as_u64()),
        "vramTotalBytes":primary.and_then(|v|v["memoryTotalBytes"].as_u64()),
        "gpus":gpus,"disks":disk_data,"hostname":System::host_name(),"os":System::name(),"osVersion":System::os_version(),
        "telemetryHost":"This computer","note":Value::Null
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(parent: Option<u32>, started: u64, cpu: f64) -> ProcessUsage {
        ProcessUsage {
            parent,
            started,
            cpu,
        }
    }

    #[test]
    fn attribution_deduplicates_overlapping_roots_and_excludes_other_apps() {
        let processes = HashMap::from([
            (1, process(None, 1, 50.0)),
            (2, process(Some(1), 2, 100.0)),
            (3, process(Some(2), 3, 200.0)),
            (4, process(None, 1, 100.0)),
            (5, process(Some(4), 2, 100.0)),
        ]);
        assert_eq!(
            owned_processes(&processes, &[1, 2]),
            HashSet::from([1, 2, 3])
        );
        let previous = HashMap::from([(1, 1), (2, 2), (3, 3)]);
        assert_eq!(
            process_cpu_percent(
                &processes,
                &owned_processes(&processes, &[1, 2]),
                &previous,
                8
            ),
            Some(43.75)
        );
    }

    #[test]
    fn a_reused_parent_pid_does_not_adopt_older_processes() {
        let processes =
            HashMap::from([(1, process(None, 5, 10.0)), (2, process(Some(1), 2, 20.0))]);
        assert_eq!(owned_processes(&processes, &[1]), HashSet::from([1]));
    }

    #[test]
    fn new_or_reused_processes_need_another_cpu_sample_but_zero_is_measurable() {
        let processes = HashMap::from([(1, process(None, 5, 0.0))]);
        let owned = HashSet::from([1]);
        assert_eq!(
            process_cpu_percent(&processes, &owned, &HashMap::new(), 8),
            None
        );
        assert_eq!(
            process_cpu_percent(&processes, &owned, &HashMap::from([(1, 4)]), 8),
            None
        );
        assert_eq!(
            process_cpu_percent(&processes, &owned, &HashMap::from([(1, 5)]), 8),
            Some(0.0)
        );
        assert_eq!(
            process_cpu_percent(&processes, &owned, &HashMap::from([(1, 5)]), 0),
            None
        );
    }

    #[test]
    fn native_owned_process_memory_is_readable_without_admin_on_supported_platforms() {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(crate::runner::attributed_process_memory(std::process::id())
            .is_some_and(|bytes| bytes > 0));
        assert_eq!(crate::runner::attributed_process_memory(u32::MAX), None);
    }

    #[test]
    fn repeated_snapshots_reuse_the_process_sample_until_its_interval_expires() {
        let mut monitor = Monitor::new();
        monitor.refresh_process_usage(None);
        let sampled_at = monitor.last_process_sample;
        assert!(monitor.identities.contains_key(&std::process::id()));
        assert_eq!(monitor.app_cpu, None); // First CPU reading has no delta.
        monitor.refresh_process_usage(None);
        assert_eq!(monitor.last_process_sample, sampled_at);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn darwin_priming_sample_is_unknown_instead_of_a_false_zero() {
        let mut monitor = Monitor::new();
        monitor.refresh_process_usage(None);
        assert!(monitor.app_cpu.is_none());
        assert!(monitor.cpu_baselines.is_empty());
        // Exercise another real process refresh without waiting on wall time.
        monitor.last_process_sample = None;
        monitor.refresh_process_usage(None);
        assert!(monitor.app_cpu.is_none());
        assert!(monitor.cpu_baselines.contains_key(&std::process::id()));
    }
}
