//! Non-admin protection for the managed runner, including its model subprocesses.
//!
//! This is deliberately a sampled safety stop, not a promise of an OS-enforced
//! allocation cap. mmap, shared GPU memory and other apps make such a promise
//! incorrect across the three desktop platforms.

use super::{push_log, LogEntry};
use crate::{
    gpu_memory::{GpuMemorySnapshot, MemoryKind},
    settings::{MemoryProtectionMode, Settings},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const MIB: u64 = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Fit below the emergency budget: driver allocations and work buffers can grow
/// after a native estimate. This is headroom, never an increase in the limit.
pub(crate) fn operating_headroom(total: u64) -> u64 {
    (total / 50).clamp(64 * MIB, 512 * MIB).min(total / 8)
}
const TRANSIENT_GRACE: Duration = Duration::from_secs(2);
const RELEASE_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct PressureWindow { since: Option<Instant>, release_started: bool, generation: u64 }
#[derive(Debug, PartialEq, Eq)]
enum PressureAction { None, Release, Stop }
impl PressureWindow {
    fn observe(&mut self, generation: u64, violated: bool, critical: bool, now: Instant) -> PressureAction {
        if self.generation != generation { *self = Self {generation, ..Default::default()}; }
        if !violated { *self = Self {generation, ..Default::default()}; return PressureAction::None; }
        if critical { return PressureAction::Stop; }
        let elapsed = now.saturating_duration_since(*self.since.get_or_insert(now));
        if elapsed >= RELEASE_DEADLINE { return PressureAction::Stop; }
        if elapsed >= TRANSIENT_GRACE && !self.release_started {
            self.release_started = true;
            return PressureAction::Release;
        }
        PressureAction::None
    }
}


/// LM Studio's verified Balanced tracked-process budget: 75% of the first
/// 16 GiB, then 85% of additional RAM. Preserve the separate physical reserve.
pub(crate) fn automatic_ram_budget(total: u64, reserve: u64) -> u64 {
    preset_ram_budget(MemoryProtectionMode::Balanced, total, reserve)
}
fn preset_ram_budget(mode: MemoryProtectionMode, total: u64, reserve: u64) -> u64 {
    let (first_percent, remaining_percent) = match mode {
        MemoryProtectionMode::Strict => (65, 85),
        MemoryProtectionMode::Relaxed => (85, 90),
        _ => (75, 85),
    };
    let first = total.min(16 * 1024 * MIB);
    let remaining = total.saturating_sub(first);
    let layered = ((u128::from(first) * first_percent + u128::from(remaining) * remaining_percent) / 100) as u64;
    layered.min(total.saturating_sub(reserve))
}

fn preset_vram_reserve(mode: MemoryProtectionMode, total: u64, custom: u64) -> u64 {
    match mode {
        MemoryProtectionMode::Relaxed | MemoryProtectionMode::Off => 0,
        MemoryProtectionMode::Strict => (2 * 1024 * MIB).min(total / 4),
        MemoryProtectionMode::Custom if custom != 0 => custom,
        _ => (1024 * MIB).min(total / 4),
    }
}
pub(super) fn fit_vram_budget(settings: &Settings, total: u64) -> Option<(u64, u64)> {
    if !settings.memory_protection_enabled() { return None; }
    let [_, _, custom_reserve, custom_limit] = settings.custom_memory_parameters();
    Some(vram_budget(settings.memory_protection_mode, total, u64::from(custom_reserve) * MIB, u64::from(custom_limit) * MIB))
}
fn vram_budget(mode: MemoryProtectionMode, total: u64, custom_reserve: u64, custom_limit: u64) -> (u64, u64) {
    let reserve = preset_vram_reserve(mode, total, custom_reserve);
    let maximum = total.saturating_sub(reserve);
    let limit = if mode == MemoryProtectionMode::Custom && custom_limit != 0 { maximum.min(custom_limit) } else { maximum };
    (reserve, limit)
}

pub(super) fn fit_ram_budget(settings: &Settings, total: u64) -> Option<(u64, u64)> {
    let policy = MemoryPolicy::resolve(settings, total).ok()?;
    policy.enabled.then_some((policy.reserve, policy.limit))
}

/// Fresh, read-only admission headroom, including applications and resident peers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdmissionRamBudget {
    pub(crate) process_limit_mib: u64,
    pub(crate) available_after_reserve_mib: u64,
    pub(crate) physical_total_mib: u64,
}

fn admission_ram_budget_from_capacity(settings: &Settings, total: u64, available: u64) -> Option<AdmissionRamBudget> {
    let (reserve, limit) = fit_ram_budget(settings, total)?;
    Some(AdmissionRamBudget {
        process_limit_mib: limit / MIB,
        available_after_reserve_mib: available.min(total).saturating_sub(reserve) / MIB,
        physical_total_mib: total / MIB,
    })
}

pub(crate) fn admission_ram_budget(settings: &Settings) -> Option<AdmissionRamBudget> {
    let mut system = System::new();
    system.refresh_memory();
    admission_ram_budget_from_capacity(settings, system.total_memory(), available_memory(&system))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryPolicy {
    enabled: bool,
    mode: MemoryProtectionMode,
    reserve: u64,
    limit: u64,
    vram_reserve: u64,
    vram_limit: u64,
}

impl MemoryPolicy {
    fn resolve(settings: &Settings, total: u64) -> Result<Self, String> {
        if !settings.memory_protection_enabled() {
            return Ok(Self {enabled: false, mode: MemoryProtectionMode::Off, reserve: 0, limit: u64::MAX, vram_reserve: 0, vram_limit: 0});
        }
        if total < 512 * MIB {
            return Err("Cannot determine a usable physical memory budget for the provider".into());
        }
        let [custom_reserve, custom_limit, custom_vram_reserve, custom_vram_limit] = settings.custom_memory_parameters();
        let reserve = match settings.memory_protection_mode {
            MemoryProtectionMode::Relaxed => 0,
            MemoryProtectionMode::Balanced => (2 * 1024 * MIB).min(total / 4),
            MemoryProtectionMode::Strict => (4 * 1024 * MIB).min(total / 4),
            _ if custom_reserve == 0 => {
            // At least 2 GiB on normal desktops, 10% on large-memory hosts;
            // never reserve over a quarter of RAM on small machines.
            (2 * 1024 * MIB).max(total / 10).min(total / 4)
            },
            _ => u64::from(custom_reserve) * MIB,
        };
        let maximum = total.checked_sub(reserve).filter(|n| *n >= 256 * MIB)
            .ok_or("The system memory reserve leaves less than 256 MiB for the provider; reduce the reserve under Custom in Settings")?;
        let limit = if custom_limit == 0 {
            if settings.memory_protection_mode == MemoryProtectionMode::Custom { automatic_ram_budget(total, reserve) } else { preset_ram_budget(settings.memory_protection_mode, total, reserve) }
        } else {
            maximum.min(u64::from(custom_limit) * MIB)
        };
        Ok(Self {
            enabled: true,
            mode: settings.memory_protection_mode,
            reserve,
            limit,
            vram_reserve: u64::from(custom_vram_reserve) * MIB,
            vram_limit: u64::from(custom_vram_limit) * MIB,
        })
    }

    pub(super) fn for_current_system(settings: &Settings) -> Result<Self, String> {
        if !settings.memory_protection_enabled() {return Self::resolve(settings, 0);}
        let mut system = System::new();
        system.refresh_memory();
        let policy = Self::resolve(settings, system.total_memory())?;
        if available_memory(&system) < policy.reserve {
            return Err(format!(
                "Not enough available RAM to keep the system reserve: {} MiB available, {} MiB reserved. Close other apps, choose a less restrictive memory profile, or adjust Custom settings.",
                available_memory(&system) / MIB,
                policy.reserve / MIB
            ));
        }
        Ok(policy)
    }

    fn violation(&self, sample: &MemorySample) -> Option<String> {
        if !self.enabled {return None;}
        if sample.resident > self.limit {
            return Some(format!(
                "Provider stopped by memory protection: the provider and its model processes use {} MiB, above the {} MiB RAM budget. Use a smaller model, reduce context, or adjust memory protection in Settings.",
                sample.resident / MIB, self.limit / MIB
            ));
        }
        // An idle router should not be killed because an unrelated app uses
        // RAM. During model loading/inference, the reserve always applies.
        if sample.has_model && sample.available < self.reserve {
            return Some(format!(
                "Provider stopped to preserve system memory: {} MiB RAM available, below the {} MiB reserve. Use a smaller model, reduce context, or adjust memory protection in Settings.",
                sample.available / MIB, self.reserve / MIB
            ));
        }
        if sample.has_model {
            for gpu in &sample.gpus {
                // Unified devices share the physical pool already protected
                // above. Never add their GPU allocations to system RAM again.
                if gpu.memory_kind != MemoryKind::Dedicated {
                    continue;
                }
                let Some(total) = gpu.total_bytes.filter(|total| *total > 0) else {
                    continue;
                };
                let (reserve, limit) = vram_budget(self.mode, total, self.vram_reserve, self.vram_limit);
                if total.saturating_sub(reserve) < 256 * MIB {
                    return Some(format!(
                        "Provider stopped by GPU memory protection: the {} MiB GPU memory reserve leaves less than 256 MiB available on {} ({} MiB total). Reduce the GPU memory reserve under Custom in Settings.",
                        reserve / MIB, gpu.name, total / MIB
                    ));
                }
                // Device counters include the desktop and other applications.
                // Only adapters actually used by our tree are sampled here.
                if gpu.used_bytes.is_some_and(|used| used > limit) {
                    return Some(format!(
                        "Provider stopped by GPU memory protection: {} uses {} MiB VRAM, above the {} MiB GPU memory limit. GPU usage includes other applications. Use a smaller model, reduce context or GPU layers, or adjust memory protection in Settings.",
                        gpu.name, gpu.used_bytes.unwrap() / MIB, limit / MIB
                    ));
                }
                if gpu
                    .available_bytes
                    .is_some_and(|available| available < reserve)
                {
                    return Some(format!(
                        "Provider stopped to preserve GPU memory: {} has {} MiB VRAM available, below the {} MiB reserve. Use a smaller model, reduce context or GPU layers, or adjust memory protection in Settings.",
                        gpu.name, gpu.available_bytes.unwrap() / MIB, reserve / MIB
                    ));
                }
            }
        }
        None
    }
    /// Only a small near-budget excursion gets a bounded grace period. Real
    /// scarcity, a large overrun or an invalid reserve still stops immediately.
    fn critical(&self, sample: &MemorySample) -> bool {
        if !self.enabled { return false; }
        let ram_slack = operating_headroom(self.limit).min(256 * MIB);
        if sample.resident > self.limit.saturating_add(ram_slack)
            || sample.has_model && sample.available < self.reserve.saturating_sub(ram_slack).max(128 * MIB)
        { return true; }
        sample.has_model && sample.gpus.iter().any(|gpu| {
            if gpu.memory_kind != MemoryKind::Dedicated { return false; }
            let Some(total) = gpu.total_bytes.filter(|n| *n > 0) else { return false; };
            let (reserve, limit) = vram_budget(self.mode, total, self.vram_reserve, self.vram_limit);
            let maximum = total.saturating_sub(reserve);
            let slack = operating_headroom(total).min(128 * MIB).min(reserve / 4);
            maximum < 256 * MIB
                || gpu.used_bytes.is_some_and(|used| used > limit.saturating_add(slack))
                || gpu.available_bytes.is_some_and(|free| free < reserve.saturating_sub(slack).max(64 * MIB))
        })
    }
}

#[derive(Clone, Default)]
struct MemorySample {
    available: u64,
    resident: u64,
    has_model: bool,
    gpus: Vec<GpuMemorySnapshot>,
}

#[derive(Clone, Copy, Debug)]
struct ProcessMemory {
    parent: Option<u32>,
    started: u64,
    resident: u64,
}

fn tree_members(
    processes: &HashMap<u32, ProcessMemory>,
    root: u32,
    started: u64,
) -> Option<HashSet<u32>> {
    if processes.get(&root)?.started != started {
        return None;
    }
    let mut tree = HashSet::from([root]);
    loop {
        let previous = tree.len();
        for (pid, process) in processes {
            if process.started >= started && process.parent.is_some_and(|p| tree.contains(&p)) {
                tree.insert(*pid);
            }
        }
        if tree.len() == previous {
            return Some(tree);
        }
    }
}

fn refresh_processes(system: &mut System) {
    // Fetch no environment, arguments, executable paths or files of other apps.
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
}

fn process_snapshot(system: &System) -> HashMap<u32, ProcessMemory> {
    system
        .processes()
        .iter()
        // sysinfo exposes Linux user threads in this map as well as processes.
        // Every thread has the same mm/RSS as its owner; counting them would
        // multiply a model's real memory by its thread count and even make an
        // idle multithreaded router look like it has a model child.
        .filter(|(_, process)| process.thread_kind().is_none())
        .map(|(pid, process)| {
            (
                pid.as_u32(),
                ProcessMemory {
                    parent: process.parent().map(|p| p.as_u32()),
                    started: process.start_time(),
                    resident: process.memory(),
                },
            )
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn proportional_resident_memory(pid: u32) -> Option<u64> {
    // PSS apportions shared resident pages between their actual processes,
    // including gguf mmap pages. Reading only owned process rollups also avoids
    // collecting paths or memory maps belonging to unrelated applications.
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    parse_proportional_memory(&rollup)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proportional_memory(rollup: &str) -> Option<u64> {
    let line = rollup.lines().find_map(|line| line.strip_prefix("Pss:"))?;
    let mut columns = line.split_whitespace();
    let kib: u64 = columns.next()?.parse().ok()?;
    if columns.next()? != "kB" {
        return None;
    }
    kib.checked_mul(1024)
}

#[cfg(target_os = "macos")]
fn physical_footprint(pid: u32) -> Option<u64> {
    // Activity Monitor's physical footprint includes memory charged to the
    // process by Metal without counting all shared resident mappings in full.
    // Same-user process usage is readable without an administrator prompt.
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            i32::try_from(pid).ok()?,
            libc::RUSAGE_INFO_V2,
            &mut usage as *mut _ as *mut libc::rusage_info_t,
        )
    };
    (result == 0).then_some(usage.ri_phys_footprint)
}

/// Attribution for resource charts. Unlike the safety guard, charts cannot use
/// a summed RSS fallback: shared pages would be displayed more than once.
pub(crate) fn attributed_process_memory(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    { proportional_resident_memory(pid) }
    #[cfg(target_os = "macos")]
    { physical_footprint(pid) }
    #[cfg(target_os = "windows")]
    { private_working_set(pid) }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    { let _ = pid; None }
}

#[cfg(target_os = "windows")]
fn private_working_set(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    // EX2 exposes private resident bytes, unlike PrivateUsage (committed virtual
    // memory). Older Windows versions can reject this counter: unknown remains
    // unknown and the chart then shows the overall total only.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() { return None; }
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        counters.PrivateWorkingSetSize = usize::MAX;
        let read = K32GetProcessMemoryInfo(process, (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(), counters.cb);
        CloseHandle(process);
        (read != 0 && counters.PrivateWorkingSetSize <= counters.WorkingSetSize)
            .then_some(counters.PrivateWorkingSetSize as u64)
    }
}

fn process_tree_memory(processes: &HashMap<u32, ProcessMemory>, tree: &HashSet<u32>) -> u64 {
    tree.iter()
        .filter_map(|pid| processes.get(pid).map(|p| (*pid, p)))
        .fold(0u64, |sum, (_pid, process)| {
            #[cfg(target_os = "linux")]
            let resident = proportional_resident_memory(_pid).unwrap_or(process.resident);
            #[cfg(target_os = "macos")]
            let resident = physical_footprint(_pid).unwrap_or(process.resident);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let resident = process.resident;
            sum.saturating_add(resident)
        })
}

pub(super) struct MemoryGuard {
    active: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    tree: Arc<OwnedTree>,
    configuration: Arc<Mutex<GuardConfiguration>>,
    /// Serializes the final identity check/kill against child reaping. A PID
    /// cannot be reused while its owned child has not been reaped.
    pub(super) lifecycle: Arc<Mutex<()>>,
}
use crate::model_api::{MemoryRecovery, RecoveryPermission};
struct GuardConfiguration {
    policy: MemoryPolicy,
    last_sample: Option<MemorySample>,
    generation: u64,
    recovery: Option<MemoryRecovery>,
}
impl GuardConfiguration {
    fn record_sample(&mut self, sample: MemorySample) -> (Option<String>, bool) {
        let violation = self.policy.violation(&sample);
        let critical = self.policy.critical(&sample);
        if violation.is_none() && self.last_sample.as_ref().is_some_and(|previous|self.policy.violation(previous).is_some()) {
            // A queued release belongs to one continuous pressure episode.
            // Recovery followed by a new excursion must receive its own grace.
            self.generation = self.generation.wrapping_add(1);
        }
        self.last_sample=Some(sample);
        (violation,critical)
    }
    fn permits_recovery(&self, generation: u64) -> bool {
        self.policy.enabled && self.generation == generation
            && self.last_sample.as_ref().is_some_and(|sample|self.policy.violation(sample).is_some())
    }
}

impl MemoryGuard {
    pub(super) fn start(
        child: &Child,
        policy: MemoryPolicy,
        logs: Arc<Mutex<VecDeque<LogEntry>>>,
    ) -> Result<Self, String> {
        let root = child.id();
        // Windows job membership must be established before the router can
        // receive an inference request and spawn its first model child.
        let tree = Arc::new(OwnedTree::attach(child)?);
        let mut system = System::new();
        refresh_processes(&mut system);
        let started = system
            .process(Pid::from_u32(root))
            .map(|process| process.start_time())
            .ok_or(
                "Cannot monitor the managed provider process; the provider was not left running",
            )?;
        let guard = Self {
            active: Arc::new(AtomicBool::new(true)),
            failure: Arc::new(Mutex::new(None)),
            tree,
            configuration: Arc::new(Mutex::new(GuardConfiguration {
                policy,
                last_sample: None,
                recovery: None,
                generation: 0,
            })),
            lifecycle: Arc::new(Mutex::new(())),
        };
        let active = guard.active.clone();
        let failure = guard.failure.clone();
        let lifecycle = guard.lifecycle.clone();
        let owned_tree = guard.tree.clone();
        let configuration = guard.configuration.clone();
        let gpu_reserve = match policy.mode {
            MemoryProtectionMode::Relaxed => "0 MiB".into(),
            MemoryProtectionMode::Strict => "2048 MiB, capped at a quarter of capacity".into(),
            MemoryProtectionMode::Custom if policy.vram_reserve != 0 => format!("{} MiB", policy.vram_reserve / MIB),
            _ => "1024 MiB, capped at a quarter of capacity".into(),
        };
        if policy.enabled {push_log(&logs, "info", format!(
            "Memory protection ({}): {} MiB system reserve, {} MiB provider RAM budget; dedicated GPU reserve/limit {}, {}; sampled every 250 ms, not an OS allocation cap",
            policy.mode.as_str(), policy.reserve / MIB, policy.limit / MIB, gpu_reserve,
            if policy.vram_limit == 0 { "capacity minus reserve".into() } else { format!("{} MiB", policy.vram_limit / MIB) }
        ));} else {push_log(&logs, "info", "Memory protection disabled; hStudio will not stop the provider based on RAM or VRAM usage".into());}
        std::thread::Builder::new().name("runner-memory-guard".into()).spawn(move || {
            let mut pressure = PressureWindow::default();
            while active.load(Ordering::Acquire) {
                system.refresh_memory();
                refresh_processes(&mut system);
                // An exited but unreaped root still anchors the owned Unix
                // process group. Stop descendants before a supervisor can
                // restart another router. Windows retains an owned job handle.
                let root_exited = system.process(Pid::from_u32(root)).is_some_and(|p| p.status() == sysinfo::ProcessStatus::Zombie);
                if root_exited {
                    let Ok(_locked) = lifecycle.lock() else { break };
                    if !active.load(Ordering::Acquire) { break }
                    if let Err(error) = owned_tree.stop_after_root_exit() {
                        push_log(&logs, "error", format!("Cannot stop model processes after router exit: {error}"));
                        drop(_locked);
                        std::thread::sleep(POLL_INTERVAL);
                        continue;
                    }
                    break;
                }
                let processes = process_snapshot(&system);
                let Some(tree) = tree_members(&processes, root, started) else { break };
                let resident = process_tree_memory(&processes, &tree);
                let sample = MemorySample {
                    available: available_memory(&system),
                    resident,
                    has_model: tree.len() > 1,
                    gpus: crate::gpu_memory::sample_for_tree(&tree),
                };
                let Ok(_locked) = lifecycle.lock() else { break };
                if !active.load(Ordering::Acquire) { break }
                let (violation, action, recovery, generation) = match configuration.lock() {
                    Ok(mut configuration) => {
                        let (violation, critical) = configuration.record_sample(sample);
                        let action = pressure.observe(configuration.generation, violation.is_some(), critical, Instant::now());
                        (violation, action, configuration.recovery.clone(), configuration.generation)
                    },
                    Err(_) => break,
                };
                if action == PressureAction::Release {
                    if let Some(recovery) = recovery {
                        let logs = logs.clone();
                        let recovery_active = active.clone();
                        let recovery_configuration = configuration.clone();
                        let permitted: RecoveryPermission = Arc::new(move || recovery_active.load(Ordering::Acquire)
                            && recovery_configuration.lock().is_ok_and(|current| current.permits_recovery(generation)));
                        let message = violation.as_deref().unwrap_or("Memory pressure").replace("Provider stopped", "Releasing model memory");
                        push_log(&logs, "warning", message);
                        // Never block the emergency sampler while native teardown runs.
                        let _ = std::thread::Builder::new().name("model-memory-release".into()).spawn(move || {
                            if let Err(error) = recovery(permitted) { push_log(&logs, "warning", format!("Could not release model memory: {error}")); }
                        });
                    }
                }
                if let Some(message) = violation.filter(|_| action == PressureAction::Stop) {
                    if !active.load(Ordering::Acquire) { break }
                    system.refresh_processes_specifics(
                        ProcessesToUpdate::Some(&[Pid::from_u32(root)]),
                        true,
                        ProcessRefreshKind::nothing(),
                    );
                    if system.process(Pid::from_u32(root)).is_none_or(|p| p.start_time() != started) {
                        break;
                    }
                    if let Ok(mut error) = failure.lock() { *error = Some(message.clone()); }
                    push_log(&logs, "error", message);
                    if let Err(error) = owned_tree.stop() {
                        push_log(&logs, "error", format!("Cannot terminate the managed provider after memory pressure: {error}"));
                        // Keep protecting the same owned tree. A failed kill
                        // cannot silently leave an overbudget runner unguarded.
                        drop(_locked);
                        std::thread::sleep(POLL_INTERVAL);
                        continue;
                    }
                    break;
                }
                drop(_locked);
                std::thread::sleep(POLL_INTERVAL);
            }
        }).map_err(|e| format!("Cannot start provider memory protection: {e}"))?;
        Ok(guard)
    }

    pub(super) fn set_recovery(&self, recovery: MemoryRecovery) {
        if let Ok(mut configuration) = self.configuration.lock() { configuration.recovery = Some(recovery); }
    }

    pub(super) fn validate_reconfiguration(&self, settings: &Settings) -> Result<(), String> {
        let next = MemoryPolicy::for_current_system(settings)?;
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| "Memory protection unavailable")?;
        self.check_policy(next)
    }

    /// The same monitor and owned process tree stay active. Synchronization
    /// with the final stop check prevents an old sample/policy killing a tree
    /// immediately after a successful configuration change.
    pub(super) fn reconfigure(&self, settings: &Settings) -> Result<(), String> {
        let next = MemoryPolicy::for_current_system(settings)?;
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| "Memory protection unavailable")?;
        self.check_policy(next)?;
        let mut configuration = self.configuration.lock().map_err(|_| "Memory protection unavailable")?;
        configuration.policy = next;
        configuration.generation = configuration.generation.wrapping_add(1);
        Ok(())
    }

    fn check_policy(&self, next: MemoryPolicy) -> Result<(), String> {
        if !self.active.load(Ordering::Acquire) || self.failure().is_some() {
            return Err(
                "Wait for the protective stop to finish before changing memory protection".into(),
            );
        }
        if !next.enabled {return Ok(());}
        let configuration = self
            .configuration
            .lock()
            .map_err(|_| "Memory protection unavailable")?;
        let sample = configuration
            .last_sample
            .as_ref()
            .ok_or("Wait for memory monitoring to initialize before changing protection")?;
        if next.violation(sample).is_some() {
            return Err("This memory profile would stop the current provider. Choose a less restrictive profile, adjust Custom limits in Settings, or stop the provider before applying it.".into());
        }
        Ok(())
    }

    pub(super) fn failure(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|value| value.clone())
    }

    pub(super) fn cancel(&self) {
        self.active.store(false, Ordering::Release);
    }

    pub(super) fn stop_tree(&self) -> Result<(), String> {
        self.tree.stop()
    }

    pub(super) fn cleanup_before_reap(&self) -> Result<bool, String> {
        #[cfg(unix)]
        {
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // WNOWAIT observes child exit without releasing its PID. Kill the
            // anchored process group before std::Child::try_wait can reap it.
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.tree.pid,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result != 0 {
                return Err(format!(
                    "Cannot inspect the owned provider lifecycle: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if unsafe { info.si_pid() } == self.tree.pid as i32 {
                self.tree.stop_after_root_exit()?;
                return Ok(true);
            }
            Ok(false)
        }
        #[cfg(not(unix))]
        Ok(true)
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn available_memory(system: &System) -> u64 {
    system.available_memory()
}

#[cfg(target_os = "macos")]
pub(crate) fn available_memory(_system: &System) -> u64 {
    // sysinfo 0.33 subtracts compressed pages from free+inactive again, which
    // can report zero available bytes on a usable Mac. Read the actual Mach
    // page counters, excluding the already-occupied compressor from this sum.
    // Purgeable pages overlap active/inactive accounting, so avoid double count.
    // These stable libSystem APIs are declared here because libc's Mach subset
    // omits mach_port_deallocate. Release the send right on every sample.
    unsafe extern "C" {
        fn mach_host_self() -> libc::mach_port_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            port: libc::mach_port_t,
        ) -> libc::kern_return_t;
        static mach_task_self_: libc::mach_port_t;
    }
    unsafe {
        let host = mach_host_self();
        let mut stat: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let result = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            &mut stat as *mut _ as *mut libc::integer_t,
            &mut count,
        );
        mach_port_deallocate(mach_task_self_, host);
        if result != libc::KERN_SUCCESS {
            return 0;
        }
        let page_size = libc::sysconf(libc::_SC_PAGESIZE);
        if page_size <= 0 {
            return 0;
        }
        u64::from(stat.free_count)
            .saturating_add(u64::from(stat.inactive_count))
            .saturating_mul(page_size as u64)
    }
}

impl Drop for MemoryGuard {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Retains kernel ownership on Windows; Unix ownership is the child's distinct
/// process group, anchored by the unreaped Child under the lifecycle mutex.
struct OwnedTree {
    #[cfg(unix)]
    pid: u32,
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for OwnedTree {}
#[cfg(windows)]
unsafe impl Sync for OwnedTree {}

impl OwnedTree {
    fn attach(child: &Child) -> Result<Self, String> {
        #[cfg(unix)]
        {
            Ok(Self { pid: child.id() })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::JobObjects::{
                    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
                    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                },
            };
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err(format!(
                        "Cannot own provider process tree: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const _,
                    std::mem::size_of_val(&limits) as u32,
                ) == 0
                    || AssignProcessToJobObject(job, child.as_raw_handle()) == 0
                {
                    let error = std::io::Error::last_os_error();
                    CloseHandle(job);
                    return Err(format!("Cannot protect provider process tree: {error}"));
                }
                Ok(Self { job })
            }
        }
    }

    fn stop(&self) -> Result<(), String> {
        #[cfg(unix)]
        {
            stop_owned_tree(self.pid)
        }
        #[cfg(windows)]
        {
            if unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job, 1) }
                == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(())
        }
    }

    fn stop_after_root_exit(&self) -> Result<(), String> {
        match self.stop() {
            Ok(()) => Ok(()),
            Err(error) => {
                #[cfg(unix)]
                {
                    // macOS reports EPERM for a process group containing only
                    // zombies. The positively observed, unreaped root still
                    // anchors the group; verify that no live member remains
                    // before permitting a reap after such a failed signal.
                    let mut system = System::new();
                    refresh_processes(&mut system);
                    let live = system.processes().iter().any(|(pid, process)| {
                        pid.as_u32() != self.pid
                            && process.status() != sysinfo::ProcessStatus::Zombie
                            && unsafe { libc::getpgid(pid.as_u32() as i32) } == self.pid as i32
                    });
                    if !live {
                        return Ok(());
                    }
                }
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
impl Drop for OwnedTree {
    fn drop(&mut self) {
        // Kill-on-close prevents model orphans even if the root router exits
        // before taskkill could discover its descendants.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

pub(super) fn stop_owned_tree(pid: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        // Runner::start gives its child a distinct process group; router-spawned
        // model instances inherit it. Never signal the app's process group.
        if pid == 0 || pid > i32::MAX as u32 {
            return Err("Invalid provider process group".into());
        }
        if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x08000000)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("taskkill exited with {status}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tiny_vram_overshoot_has_bounded_recovery_but_real_scarcity_is_immediate() {
        let policy = MemoryPolicy::resolve(&Settings::default(), 64 * 1024 * MIB).unwrap();
        let total = 24560 * MIB;
        let mut sample = MemorySample { available: 32 * 1024 * MIB, has_model: true, gpus: vec![GpuMemorySnapshot {
            id:"gpu".into(),name:"RX 6800 XT".into(),memory_kind:MemoryKind::Dedicated,
            total_bytes:Some(total),used_bytes:Some(23540*MIB),available_bytes:Some(1020*MIB),
            utilization_percent:None,temperature_celsius:None,power_watts:None,
        }], ..Default::default() };
        assert!(policy.violation(&sample).is_some());
        assert!(!policy.critical(&sample), "A 4 MiB excursion is not physical exhaustion");
        let now = Instant::now(); let mut pressure = PressureWindow::default();
        assert_eq!(pressure.observe(0,true,false,now),PressureAction::None);
        assert_eq!(pressure.observe(0,true,false,now+Duration::from_millis(1999)),PressureAction::None);
        assert_eq!(pressure.observe(0,true,false,now+Duration::from_secs(2)),PressureAction::Release);
        assert_eq!(pressure.observe(0,true,false,now+Duration::from_secs(3)),PressureAction::None);
        assert_eq!(pressure.observe(0,true,false,now+Duration::from_secs(5)),PressureAction::Stop);
        assert_eq!(pressure.observe(0,false,false,now+Duration::from_secs(6)),PressureAction::None);
        assert_eq!(pressure.observe(0,true,false,now+Duration::from_secs(7)),PressureAction::None);
        sample.gpus[0].available_bytes=Some(32*MIB); sample.gpus[0].used_bytes=Some(total-32*MIB);
        assert!(policy.critical(&sample));
        assert_eq!(pressure.observe(0,true,true,now+Duration::from_secs(7)),PressureAction::Stop);
    }

    #[test]
    fn a_policy_change_starts_a_fresh_pressure_grace_period() {
        let now = Instant::now();
        let mut pressure = PressureWindow::default();
        assert_eq!(pressure.observe(1, true, false, now), PressureAction::None);
        assert_eq!(pressure.observe(1, true, false, now + Duration::from_secs(2)), PressureAction::Release);
        assert_eq!(pressure.observe(2, true, false, now + Duration::from_secs(4)), PressureAction::None);
        assert_eq!(pressure.observe(2, true, false, now + Duration::from_secs(6)), PressureAction::Release);
        assert_eq!(pressure.observe(2, true, false, now + Duration::from_secs(9)), PressureAction::Stop);
    }

    #[test]
    fn queued_release_is_cancelled_when_pressure_clears_even_if_it_returns() {
        let policy=MemoryPolicy::resolve(&Settings::default(),16*1024*MIB).unwrap();
        let mut configuration=GuardConfiguration {policy,last_sample:None,generation:0,recovery:None};
        let mut sample=MemorySample {resident:policy.limit+4*MIB,available:8*1024*MIB,has_model:true,..Default::default()};
        configuration.record_sample(sample.clone());let generation=configuration.generation;
        assert!(configuration.permits_recovery(generation));
        sample.resident=policy.limit-100*MIB;configuration.record_sample(sample.clone());
        assert!(!configuration.permits_recovery(generation));
        sample.resident=policy.limit+4*MIB;configuration.record_sample(sample);
        assert!(!configuration.permits_recovery(generation),"A new episode cannot reuse an earlier release decision");
        assert!(configuration.permits_recovery(configuration.generation));
        configuration.policy.enabled=false;assert!(!configuration.permits_recovery(configuration.generation));
    }

    #[test]
    fn operating_headroom_is_bounded_and_never_more_than_an_eighth_of_capacity() {
        assert_eq!(operating_headroom(24*1024*MIB),24*1024*MIB/50);
        assert_eq!(operating_headroom(64*1024*MIB),512*MIB);
        assert_eq!(operating_headroom(256*MIB),32*MIB);
    }

    #[test]
    fn admission_budget_measures_headroom_without_replacing_manual_or_disabled_policy() {
        let total=16*1024*MIB;
        let settings=Settings::default();
        assert_eq!(admission_ram_budget_from_capacity(&settings,total,8*1024*MIB),Some(AdmissionRamBudget {process_limit_mib:12*1024,available_after_reserve_mib:6*1024,physical_total_mib:16*1024}));
        assert_eq!(admission_ram_budget_from_capacity(&settings,total,1024*MIB).unwrap().available_after_reserve_mib,0);
        let manual=Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, runner_memory_limit_mib:4096,..settings.clone()};
        assert_eq!(admission_ram_budget_from_capacity(&manual,total,8*1024*MIB).unwrap().process_limit_mib,4096);
        let disabled=Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Off,..settings};
        assert_eq!(admission_ram_budget_from_capacity(&disabled,total,8*1024*MIB),None);
    }

    #[test]
    fn disabled_protection_bypasses_budgets_and_ram_vram_stops() {
        let settings = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Off, memory_reserve_mib: 1_048_576, vram_reserve_mib: 1_048_576, ..Default::default()};
        let policy = MemoryPolicy::resolve(&settings, 0).unwrap();
        assert!(!policy.enabled);
        assert!(MemoryPolicy::for_current_system(&settings).is_ok());
        let mut sample = MemorySample {available: 0, resident: u64::MAX, has_model: true, ..Default::default()};
        assert!(policy.violation(&sample).is_none());
        sample.gpus.push(GpuMemorySnapshot {id: "fixture".into(), name: "GPU".into(), memory_kind: MemoryKind::Dedicated, total_bytes: Some(8 * 1024 * MIB), used_bytes: Some(8 * 1024 * MIB), available_bytes: Some(0), utilization_percent: None, temperature_celsius: None, power_watts: None});
        assert!(policy.violation(&sample).is_none());
        let enabled = MemoryPolicy::resolve(&Settings::default(), 16 * 1024 * MIB).unwrap();
        assert!(enabled.violation(&sample).is_some());
    }

    #[test]
    fn automatic_and_manual_budgets_preserve_physical_headroom() {
        let settings = Settings::default();
        let small = MemoryPolicy::resolve(&settings, 4 * 1024 * MIB).unwrap();
        assert_eq!(small.reserve, 1024 * MIB);
        assert_eq!(small.limit, 3 * 1024 * MIB);
        let normal = MemoryPolicy::resolve(&settings, 16 * 1024 * MIB).unwrap();
        assert_eq!(normal.reserve, 2 * 1024 * MIB);
        assert_eq!(normal.limit, 12 * 1024 * MIB);
        let large = MemoryPolicy::resolve(&settings, 64 * 1024 * MIB).unwrap();
        assert_eq!(large.reserve, 2 * 1024 * MIB);
        assert_eq!(large.limit, (12 * 1024 * MIB) + (48 * 1024 * MIB * 85 / 100));
        let manual = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, memory_reserve_mib: 4096,
            runner_memory_limit_mib: 60 * 1024,
            ..settings
        };
        let budget = MemoryPolicy::resolve(&manual, 16 * 1024 * MIB).unwrap();
        assert_eq!(budget.reserve, 4096 * MIB);
        assert_eq!(budget.limit, 12 * 1024 * MIB);
        assert!(MemoryPolicy::resolve(&manual, 4 * 1024 * MIB).is_err());
    }

    #[test]
    fn layered_auto_budget_clamps_to_reserve_but_preserves_manual_limits_and_unified_accounting() {
        let total = 16 * 1024 * MIB;
        assert_eq!(automatic_ram_budget(total, 6 * 1024 * MIB), 10 * 1024 * MIB);
        assert_eq!(automatic_ram_budget(u64::MAX, 0), ((u128::from(16 * 1024 * MIB) * 75 + u128::from(u64::MAX - 16 * 1024 * MIB) * 85) / 100) as u64);
        let manual = MemoryPolicy::resolve(&Settings { memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, runner_memory_limit_mib: 14 * 1024, ..Default::default() }, total).unwrap();
        assert_eq!(manual.limit, 14 * 1024 * MIB);
        let policy = MemoryPolicy::resolve(&Settings::default(), total).unwrap();
        let unified = MemorySample { available: 4 * 1024 * MIB, resident: 11 * 1024 * MIB, has_model: true, gpus: vec![GpuMemorySnapshot { id: "unified".into(), name: "Unified GPU".into(), memory_kind: MemoryKind::Unified, total_bytes: Some(total), used_bytes: Some(total), available_bytes: Some(0), utilization_percent: None, temperature_celsius: None, power_watts: None }] };
        assert!(policy.violation(&unified).is_none());
    }

    #[test]
    fn presets_use_verified_layered_ram_budgets_and_explicit_zero_margins() {
        for total in [512 * MIB, 4 * 1024 * MIB, 16 * 1024 * MIB, 64 * 1024 * MIB] {
            let strict = MemoryPolicy::resolve(&Settings {memory_protection_mode: MemoryProtectionMode::Strict, ..Default::default()}, total).unwrap();
            let balanced = MemoryPolicy::resolve(&Settings::default(), total).unwrap();
            let relaxed = MemoryPolicy::resolve(&Settings {memory_protection_mode: MemoryProtectionMode::Relaxed, ..Default::default()}, total).unwrap();
            assert_eq!(strict.reserve, (4 * 1024 * MIB).min(total / 4));
            assert_eq!(balanced.reserve, (2 * 1024 * MIB).min(total / 4));
            assert_eq!(relaxed.reserve, 0);
            assert!(strict.limit <= balanced.limit && balanced.limit <= relaxed.limit);
            assert!(strict.limit <= total - strict.reserve);
            let first = total.min(16 * 1024 * MIB);
            let remainder = total - first;
            assert_eq!(relaxed.limit, ((u128::from(first) * 85 + u128::from(remainder) * 90) / 100) as u64);
        }
        let total = 24 * 1024 * MIB;
        for (mode, reserve) in [(MemoryProtectionMode::Strict, 2048 * MIB), (MemoryProtectionMode::Balanced, 1024 * MIB), (MemoryProtectionMode::Relaxed, 0)] {
            assert_eq!(fit_vram_budget(&Settings {memory_protection_mode:mode, ..Default::default()}, total), Some((reserve, total - reserve)));
        }
        let relaxed = Settings {memory_protection_mode:MemoryProtectionMode::Relaxed, ..Default::default()};
        assert_eq!(relaxed.memory_gpu_fit_margin_mib(), 0);
        assert_eq!(fit_vram_budget(&relaxed, 512 * MIB), Some((0, 512 * MIB)));
        assert_eq!(fit_vram_budget(&Settings {memory_protection_mode:MemoryProtectionMode::Off, ..Default::default()}, total), None);
    }

    #[test]
    fn presets_ignore_hidden_custom_values_without_erasing_them() {
        let mut settings = Settings {memory_reserve_mib:1_048_576, runner_memory_limit_mib:256,
            vram_reserve_mib:1_048_576, runner_vram_limit_mib:256, ..Default::default()};
        let total = 64 * 1024 * MIB;
        let policy = MemoryPolicy::resolve(&settings, total).unwrap();
        let default = MemoryPolicy::resolve(&Settings::default(), total).unwrap();
        assert_eq!(policy.reserve, default.reserve);
        assert_eq!(policy.limit, default.limit);
        assert_eq!(fit_vram_budget(&settings, total), fit_vram_budget(&Settings::default(), total));
        assert_eq!(settings.memory_policy_key(), Settings::default().memory_policy_key());
        assert_eq!(settings.vram_reserve_mib, 1_048_576);
        settings.memory_protection_mode = MemoryProtectionMode::Custom;
        assert!(MemoryPolicy::resolve(&settings, total).is_err());
        let custom_auto = MemoryPolicy::resolve(&Settings {memory_protection_mode:MemoryProtectionMode::Custom, ..Default::default()}, total).unwrap();
        assert_eq!(custom_auto.reserve, total / 10);
        assert!(custom_auto.reserve > default.reserve);
    }

    #[test]
    fn pressure_stops_active_model_trees_but_not_an_idle_router() {
        let policy = MemoryPolicy {
            enabled: true, mode: MemoryProtectionMode::Custom,
            reserve: 2048 * MIB,
            limit: 12 * 1024 * MIB,
            vram_reserve: 0,
            vram_limit: 0,
        };
        let mut sample = MemorySample {
            available: 1024 * MIB,
            resident: 50 * MIB,
            ..MemorySample::default()
        };
        assert!(policy.violation(&sample).is_none());
        sample.has_model = true;
        let reserve_message = policy.violation(&sample).unwrap();
        assert!(reserve_message.contains("reserve"));
        assert!(reserve_message.contains("adjust memory protection in Settings"));
        sample.available = 8 * 1024 * MIB;
        sample.resident = 13 * 1024 * MIB;
        let budget_message = policy.violation(&sample).unwrap();
        assert!(budget_message.contains("RAM budget"));
        assert!(budget_message.contains("Use a smaller model, reduce context"));
        assert!(budget_message.contains("adjust memory protection in Settings"));
        sample.resident = 6 * 1024 * MIB;
        sample.gpus = vec![GpuMemorySnapshot {
            id: "card0".into(),
            name: "renderD128".into(),
            memory_kind: MemoryKind::Dedicated,
            available_bytes: Some(100 * MIB),
            used_bytes: Some(8 * 1024 * MIB - 100 * MIB),
            total_bytes: Some(8 * 1024 * MIB),
            utilization_percent: None,
            temperature_celsius: None,
            power_watts: None,
        }];
        let gpu_message = policy.violation(&sample).unwrap();
        assert!(gpu_message.contains("GPU memory"));
        assert!(gpu_message.contains("GPU layers"));
        assert!(gpu_message.contains("Settings"));
    }

    #[test]
    fn gpu_reserves_and_limits_are_configurable_and_do_not_double_count_unified_memory() {
        let settings = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, vram_reserve_mib: 512,
            runner_vram_limit_mib: 6 * 1024,
            ..Settings::default()
        };
        let policy = MemoryPolicy::resolve(&settings, 32 * 1024 * MIB).unwrap();
        let mut sample = MemorySample {
            available: 16 * 1024 * MIB,
            resident: 1024 * MIB,
            has_model: true,
            gpus: vec![GpuMemorySnapshot {
                id: "gpu0".into(),
                name: "Dedicated GPU".into(),
                memory_kind: MemoryKind::Dedicated,
                total_bytes: Some(8 * 1024 * MIB),
                used_bytes: Some(5 * 1024 * MIB),
                available_bytes: Some(3 * 1024 * MIB),
                utilization_percent: None,
                temperature_celsius: None,
                power_watts: None,
            }],
        };
        assert!(policy.violation(&sample).is_none());
        sample.gpus[0].used_bytes = Some(7 * 1024 * MIB);
        let message = policy.violation(&sample).unwrap();
        assert!(message.contains("GPU memory limit"));
        assert!(message.contains("includes other applications"));
        sample.gpus[0].memory_kind = MemoryKind::Unified;
        assert!(policy.violation(&sample).is_none());
        sample.gpus[0].memory_kind = MemoryKind::Unknown;
        assert!(policy.violation(&sample).is_none());
        sample.gpus[0].memory_kind = MemoryKind::Dedicated;
        sample.gpus[0].used_bytes = None;
        sample.gpus[0].available_bytes = None;
        assert!(
            policy.violation(&sample).is_none(),
            "Unknown telemetry is never invented"
        );
        sample.gpus[0].available_bytes = Some(256 * MIB);
        assert!(policy.violation(&sample).unwrap().contains("reserve"));
        let invalid_reserve = MemoryPolicy {
            vram_reserve: 8 * 1024 * MIB,
            ..policy
        };
        assert!(invalid_reserve
            .violation(&sample)
            .unwrap()
            .contains("Reduce the GPU memory reserve"));
    }

    #[test]
    fn proportional_memory_counts_only_the_pss_counter_once() {
        let sample = "Rss: 1048576 kB\nPss: 524288 kB\nPss_Anon: 131072 kB\nPss_File: 393216 kB\n";
        assert_eq!(parse_proportional_memory(sample), Some(512 * MIB));
        assert_eq!(parse_proportional_memory("Rss: 100 kB\n"), None);
        assert_eq!(parse_proportional_memory("Pss: 50 MB\n"), None);
        assert_eq!(
            parse_proportional_memory("Pss: 18446744073709551615 kB\n"),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_can_read_its_actual_physical_footprint_without_privileges() {
        assert!(physical_footprint(std::process::id()).is_some_and(|bytes| bytes > 0));
        assert_eq!(physical_footprint(u32::MAX), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_thread_entries_do_not_multiply_memory_or_count_as_model_processes() {
        use std::sync::mpsc;
        let (send_tid, receive_tid) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            send_tid
                .send(unsafe { libc::syscall(libc::SYS_gettid) as u32 })
                .unwrap();
            wait.recv().unwrap();
        });
        let tid = receive_tid.recv().unwrap();
        let mut system = System::new();
        refresh_processes(&mut system);
        let process = system.process(Pid::from_u32(std::process::id())).unwrap();
        let started = process.start_time();
        assert!(
            system
                .process(Pid::from_u32(tid))
                .unwrap()
                .thread_kind()
                .is_some(),
            "Regression fixture requires sysinfo's Linux thread entries"
        );
        let snapshot = process_snapshot(&system);
        assert!(snapshot.contains_key(&std::process::id()));
        assert!(
            !snapshot.contains_key(&tid),
            "The worker shares its owner's memory and is not another process"
        );
        assert!(!tree_members(&snapshot, std::process::id(), started)
            .unwrap()
            .contains(&tid));
        release.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn tree_tracking_excludes_unrelated_processes_and_reused_pids() {
        let process = |parent, started, resident| ProcessMemory {
            parent,
            started,
            resident,
        };
        let mut processes = HashMap::from([
            (10, process(Some(1), 100, 10)),
            (11, process(Some(10), 101, 100)),
            (12, process(Some(11), 102, 1000)),
            (20, process(Some(1), 90, 2000)),
            (21, process(Some(10), 80, 2000)),
        ]);
        assert_eq!(
            tree_members(&processes, 10, 100).unwrap(),
            HashSet::from([10, 11, 12])
        );
        processes.get_mut(&10).unwrap().started = 110;
        assert!(tree_members(&processes, 10, 100).is_none());
        processes.remove(&10);
        assert!(tree_members(&processes, 10, 100).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn live_threshold_update_keeps_monitor_and_rejects_an_incompatible_budget() {
        use std::{os::unix::process::CommandExt, process::Command, time::Instant};
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec sleep 60"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let guard = MemoryGuard::start(
            &child,
            MemoryPolicy {
                enabled: true, mode: MemoryProtectionMode::Custom,
                reserve: 0,
                limit: u64::MAX,
                vram_reserve: 0,
                vram_limit: 0,
            },
            Arc::new(Mutex::new(VecDeque::new())),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while guard.configuration.lock().unwrap().last_sample.is_none() && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        let settings = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, memory_reserve_mib: 512,
            runner_memory_limit_mib: 8192,
            ..Default::default()
        };
        guard.reconfigure(&settings).unwrap();
        let limit = guard.configuration.lock().unwrap().policy.limit;
        assert!(limit <= 8192 * MIB);
        assert!(guard.failure().is_none());
        assert!(child.try_wait().unwrap().is_none());
        {
            let _lifecycle = guard.lifecycle.lock().unwrap();
            // A deterministic sample exercises rejection without allocating
            // gigabytes or inducing real pressure on the test host.
            guard
                .configuration
                .lock()
                .unwrap()
                .last_sample
                .as_mut()
                .unwrap()
                .resident = 10 * 1024 * MIB;
            let next = MemoryPolicy {
                enabled: true, mode: MemoryProtectionMode::Custom,
                reserve: 0,
                limit: 1024 * MIB,
                vram_reserve: 0,
                vram_limit: 0,
            };
            assert!(guard.check_policy(next).unwrap_err().contains("would stop"));
            assert_eq!(guard.configuration.lock().unwrap().policy.limit, limit);
            guard
                .configuration
                .lock()
                .unwrap()
                .last_sample
                .as_mut()
                .unwrap()
                .resident = 0;
        }
        let impossible = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, memory_reserve_mib: u32::MAX,
            ..settings.clone()
        };
        assert!(guard.reconfigure(&impossible).is_err());
        let disabled = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Off, ..impossible};
        guard.reconfigure(&disabled).unwrap();
        assert!(!guard.configuration.lock().unwrap().policy.enabled);
        assert!(guard.failure().is_none());
        guard.reconfigure(&settings).unwrap();
        assert!(guard.configuration.lock().unwrap().policy.enabled);
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(child.id(), pid);
        guard.cancel();
        guard.stop_tree().unwrap();
        child.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn safety_stop_terminates_only_its_owned_process_group_and_latches_error() {
        use std::{os::unix::process::CommandExt, process::Command, time::Instant};
        let child = Command::new("/bin/sh")
            .args(["-c", "sleep 60 & wait"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        assert_eq!(unsafe { libc::getpgid(pid as i32) }, pid as i32);
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        // A zero-byte test-only threshold triggers protection on a sleeping
        // process. No model, large allocation or real memory pressure involved.
        let guard = MemoryGuard::start(
            &child,
            MemoryPolicy {
                enabled: true, mode: MemoryProtectionMode::Custom,
                reserve: 0,
                limit: 0,
                vram_reserve: 0,
                vram_limit: 0,
            },
            logs.clone(),
        )
        .unwrap();
        let mut runner = super::super::Runner::default();
        runner.child = Some(child);
        runner.memory_guard = Some(guard);
        runner.logs = logs;
        let deadline = Instant::now() + Duration::from_secs(5);
        while runner.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !runner.running(),
            "The owned sleeping provider must be stopped"
        );
        assert!(
            runner.memory_safety_blocked(),
            "Supervisor must not restart after a safety stop"
        );
        assert!(runner.last_error.as_ref().unwrap().contains("RAM budget"));
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        let error = runner.last_error.clone().unwrap();
        runner.clear_error(&error).unwrap();
        assert!(runner.last_error.is_none());
        assert!(!runner.running());
        assert!(
            runner.last_error.is_none(),
            "Sampling must not restore an acknowledged error"
        );
        assert!(
            runner.memory_safety_blocked(),
            "Dismissal must not re-enable watchdog restarts"
        );
        runner.stop().unwrap();
        assert!(!runner.memory_safety_blocked());
    }

    #[cfg(unix)]
    #[test]
    fn exited_router_is_not_reaped_until_its_model_group_is_stopped() {
        use std::{fs, os::unix::process::CommandExt, process::Command, time::Instant};
        let pidfile = std::env::temp_dir().join(format!("ld-orphan-{}.pid", uuid::Uuid::new_v4()));
        let child = Command::new("/bin/sh")
            .args([
                "-c",
                "sleep 60 & echo $! > \"$1\"; sleep 0.1; exit 0",
                "guard-test",
            ])
            .arg(&pidfile)
            .process_group(0)
            .spawn()
            .unwrap();
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        let guard = MemoryGuard::start(
            &child,
            MemoryPolicy {
                enabled: true, mode: MemoryProtectionMode::Custom,
                reserve: 0,
                limit: u64::MAX,
                vram_reserve: 0,
                vram_limit: 0,
            },
            logs.clone(),
        )
        .unwrap();
        let mut runner = super::super::Runner::default();
        runner.child = Some(child);
        runner.memory_guard = Some(guard);
        runner.logs = logs;
        let deadline = Instant::now() + Duration::from_secs(5);
        while runner.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!runner.running());
        let model: u32 = fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut system = System::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            refresh_processes(&mut system);
            let dead = system
                .process(Pid::from_u32(model))
                .is_none_or(|p| p.status() == sysinfo::ProcessStatus::Zombie);
            if dead {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Router must not leave an unmonitored model running"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !runner.memory_safety_blocked(),
            "Unexpected exit may retry; safety stops remain distinct"
        );
        fs::remove_file(pidfile).unwrap();
    }
}
