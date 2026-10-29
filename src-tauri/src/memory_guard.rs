//! Non-admin protection for the managed runner, including its model subprocesses.
//!
//! This is deliberately a sampled safety stop, not a promise of an OS-enforced
//! allocation cap. mmap, shared GPU memory and other apps make such a promise
//! incorrect across the three desktop platforms.

use super::{push_log, LogEntry};
use crate::settings::Settings;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const MIB: u64 = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryPolicy {
    reserve: u64,
    limit: u64,
}

impl MemoryPolicy {
    fn resolve(settings: &Settings, total: u64) -> Result<Self, String> {
        if total < 512 * MIB {
            return Err("Cannot determine a usable physical memory budget for the runner".into());
        }
        let reserve = if settings.memory_reserve_mib == 0 {
            // At least 2 GiB on normal desktops, 10% on large-memory hosts;
            // never reserve over a quarter of RAM on small machines.
            (2 * 1024 * MIB).max(total / 10).min(total / 4)
        } else {
            u64::from(settings.memory_reserve_mib) * MIB
        };
        let maximum = total.checked_sub(reserve).filter(|n| *n >= 256 * MIB)
            .ok_or("The system memory reserve leaves less than 256 MiB for the runner; reduce it in Settings")?;
        let limit = if settings.runner_memory_limit_mib == 0 {
            maximum
        } else {
            maximum.min(u64::from(settings.runner_memory_limit_mib) * MIB)
        };
        Ok(Self { reserve, limit })
    }

    pub(super) fn for_current_system(settings: &Settings) -> Result<Self, String> {
        let mut system = System::new();
        system.refresh_memory();
        let policy = Self::resolve(settings, system.total_memory())?;
        if available_memory(&system) < policy.reserve {
            return Err(format!(
                "Not enough available RAM to keep the system reserve: {} MiB available, {} MiB reserved. Close other apps or reduce the reserve in Settings",
                available_memory(&system) / MIB,
                policy.reserve / MIB
            ));
        }
        Ok(policy)
    }

    fn violation(&self, sample: &MemorySample) -> Option<String> {
        if sample.resident > self.limit {
            return Some(format!(
                "Runner stopped by memory protection: the runner and its model processes use {} MiB, above the {} MiB RAM budget. Use a smaller model, reduce context, or adjust memory protection in Settings.",
                sample.resident / MIB, self.limit / MIB
            ));
        }
        // An idle router should not be killed because an unrelated app uses
        // RAM. During model loading/inference, the reserve always applies.
        if sample.has_model && sample.available < self.reserve {
            return Some(format!(
                "Runner stopped to preserve system memory: {} MiB RAM available, below the {} MiB reserve. Use a smaller model, reduce context, or adjust memory protection in Settings.",
                sample.available / MIB, self.reserve / MIB
            ));
        }
        if sample.has_model {
            for gpu in &sample.gpus {
                // This is emergency headroom, separate from llama.cpp's 1 GiB
                // predictive fit target. Only devices opened by our tree count.
                let reserve = (256 * MIB).min(gpu.total / 20);
                if gpu.available < reserve {
                    return Some(format!(
                        "Runner stopped to preserve GPU memory: {} has {} MiB VRAM available, below its {} MiB safety margin. Use a smaller model, reduce context, or reduce GPU layers.",
                        gpu.name, gpu.available / MIB, reserve / MIB
                    ));
                }
            }
        }
        None
    }
}

#[derive(Default)]
struct MemorySample {
    available: u64,
    resident: u64,
    has_model: bool,
    gpus: Vec<GpuMemory>,
}

struct GpuMemory {
    name: String,
    available: u64,
    total: u64,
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

pub(super) struct MemoryGuard {
    active: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    tree: Arc<OwnedTree>,
    /// Serializes the final identity check/kill against child reaping. A PID
    /// cannot be reused while its owned child has not been reaped.
    pub(super) lifecycle: Arc<Mutex<()>>,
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
            .ok_or("Cannot monitor the managed runner process; the runner was not left running")?;
        let guard = Self {
            active: Arc::new(AtomicBool::new(true)),
            failure: Arc::new(Mutex::new(None)),
            tree,
            lifecycle: Arc::new(Mutex::new(())),
        };
        let active = guard.active.clone();
        let failure = guard.failure.clone();
        let lifecycle = guard.lifecycle.clone();
        let owned_tree = guard.tree.clone();
        push_log(&logs, "info", format!(
            "Memory protection: {} MiB system reserve, {} MiB runner RAM budget; sampled every 250 ms, not an OS allocation cap",
            policy.reserve / MIB, policy.limit / MIB
        ));
        std::thread::Builder::new().name("runner-memory-guard".into()).spawn(move || {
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
                let resident = tree.iter().filter_map(|pid| processes.get(pid))
                    .fold(0u64, |sum, process| sum.saturating_add(process.resident));
                let sample = MemorySample {
                    available: available_memory(&system),
                    resident,
                    has_model: tree.len() > 1,
                    gpus: gpu_memory_for_tree(&tree),
                };
                if let Some(message) = policy.violation(&sample) {
                    let Ok(_locked) = lifecycle.lock() else { break };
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
                        push_log(&logs, "error", format!("Cannot terminate the managed runner after memory pressure: {error}"));
                        // Keep protecting the same owned tree. A failed kill
                        // cannot silently leave an overbudget runner unguarded.
                        drop(_locked);
                        std::thread::sleep(POLL_INTERVAL);
                        continue;
                    }
                    break;
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        }).map_err(|e| format!("Cannot start runner memory protection: {e}"))?;
        Ok(guard)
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
                    "Cannot inspect the owned runner lifecycle: {}",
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
fn available_memory(system: &System) -> u64 {
    system.available_memory()
}

#[cfg(target_os = "macos")]
fn available_memory(_system: &System) -> u64 {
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
                        "Cannot own runner process tree: {}",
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
                    return Err(format!("Cannot protect runner process tree: {error}"));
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
            return Err("Invalid runner process group".into());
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

#[cfg(target_os = "linux")]
fn gpu_memory_for_tree(tree: &HashSet<u32>) -> Vec<GpuMemory> {
    use std::{fs, path::Path};
    // Attribute DRM devices using owned process FDs. Low memory on another
    // adapter, or another app's descriptor, cannot stop an idle runner.
    let mut devices = HashSet::new();
    for pid in tree {
        if let Ok(files) = fs::read_dir(format!("/proc/{pid}/fd")) {
            for file in files.flatten().take(4096) {
                if let Ok(target) = fs::read_link(file.path()) {
                    if target.parent() == Some(Path::new("/dev/dri")) {
                        if let Some(name) = target.file_name() {
                            devices.insert(name.to_owned());
                        }
                    }
                }
            }
        }
    }
    let mut seen = HashSet::new();
    let mut result = vec![];
    for name in devices {
        let device = Path::new("/sys/class/drm").join(&name).join("device");
        let Ok(canonical) = device.canonicalize() else {
            continue;
        };
        if !seen.insert(canonical) {
            continue;
        }
        let read = |field| {
            fs::read_to_string(device.join(field))
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
        };
        if let (Some(total), Some(used)) = (read("mem_info_vram_total"), read("mem_info_vram_used"))
        {
            if total > 0 {
                result.push(GpuMemory {
                    name: name.to_string_lossy().to_string(),
                    available: total.saturating_sub(used),
                    total,
                });
            }
        }
    }
    result
}

#[cfg(not(target_os = "linux"))]
fn gpu_memory_for_tree(_: &HashSet<u32>) -> Vec<GpuMemory> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_and_manual_budgets_preserve_physical_headroom() {
        let settings = Settings::default();
        let small = MemoryPolicy::resolve(&settings, 4 * 1024 * MIB).unwrap();
        assert_eq!(small.reserve, 1024 * MIB);
        let normal = MemoryPolicy::resolve(&settings, 16 * 1024 * MIB).unwrap();
        assert_eq!(normal.reserve, 2 * 1024 * MIB);
        let large = MemoryPolicy::resolve(&settings, 64 * 1024 * MIB).unwrap();
        assert_eq!(large.reserve, (64 * 1024 * MIB) / 10);
        let manual = Settings {
            memory_reserve_mib: 4096,
            runner_memory_limit_mib: 60 * 1024,
            ..settings
        };
        let budget = MemoryPolicy::resolve(&manual, 16 * 1024 * MIB).unwrap();
        assert_eq!(budget.reserve, 4096 * MIB);
        assert_eq!(budget.limit, 12 * 1024 * MIB);
        assert!(MemoryPolicy::resolve(&manual, 4 * 1024 * MIB).is_err());
    }

    #[test]
    fn pressure_stops_active_model_trees_but_not_an_idle_router() {
        let policy = MemoryPolicy {
            reserve: 2048 * MIB,
            limit: 12 * 1024 * MIB,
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
        sample.gpus = vec![GpuMemory {
            name: "renderD128".into(),
            available: 100 * MIB,
            total: 8 * 1024 * MIB,
        }];
        let gpu_message = policy.violation(&sample).unwrap();
        assert!(gpu_message.contains("GPU memory"));
        assert!(gpu_message.contains("reduce GPU layers"));
        assert!(!gpu_message.contains("Settings"));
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
                reserve: 0,
                limit: 0,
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
            "The owned sleeping runner must be stopped"
        );
        assert!(
            runner.memory_safety_blocked(),
            "Supervisor must not restart after a safety stop"
        );
        assert!(runner.last_error.as_ref().unwrap().contains("RAM budget"));
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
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
                reserve: 0,
                limit: u64::MAX,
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
