//! Owns the native router process tree independently of model memory policy.

#[cfg(unix)]
use super::{push_log, LogEntry};
#[cfg(unix)]
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use std::{
    process::Child,
    sync::{Arc, Mutex},
};

pub(super) struct ProcessGuard {
    tree: Arc<OwnedTree>,
    #[cfg(unix)]
    active: Arc<AtomicBool>,
    // The unreaped child anchors the process group until cleanup is complete.
    pub(super) lifecycle: Arc<Mutex<()>>,
}

impl ProcessGuard {
    pub(super) fn start(
        child: &Child,
        _logs: Arc<Mutex<std::collections::VecDeque<super::LogEntry>>>,
    ) -> Result<Self, String> {
        // Attach the Windows job before accepting requests through the router.
        let guard = Self {
            tree: Arc::new(OwnedTree::attach(child)?),
            #[cfg(unix)]
            active: Arc::new(AtomicBool::new(true)),
            lifecycle: Arc::new(Mutex::new(())),
        };
        #[cfg(unix)]
        guard.monitor_exit(_logs)?;
        Ok(guard)
    }

    #[cfg(unix)]
    fn monitor_exit(&self, logs: Arc<Mutex<VecDeque<LogEntry>>>) -> Result<(), String> {
        let tree = self.tree.clone();
        let active = self.active.clone();
        let lifecycle = self.lifecycle.clone();
        std::thread::Builder::new()
            .name("runner-process-monitor".into())
            .spawn(move || {
                while active.load(Ordering::Acquire) {
                    let Ok(locked) = lifecycle.lock() else { break };
                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    match tree.cleanup_before_reap() {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) => push_log(&logs, "error", error),
                    }
                    drop(locked);
                    std::thread::sleep(Duration::from_millis(250));
                }
            })
            .map_err(|error| format!("Cannot monitor the managed provider process: {error}"))?;
        Ok(())
    }

    pub(super) fn cancel(&self) {
        #[cfg(unix)]
        self.active.store(false, Ordering::Release);
    }

    pub(super) fn stop_tree(&self) -> Result<(), String> {
        self.tree.stop()
    }

    pub(super) fn cleanup_before_reap(&self) -> Result<bool, String> {
        #[cfg(unix)]
        return self.tree.cleanup_before_reap();
        #[cfg(not(unix))]
        Ok(true)
    }
}

impl Drop for ProcessGuard {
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

    #[cfg(unix)]
    fn cleanup_before_reap(&self) -> Result<bool, String> {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // WNOWAIT observes child exit without releasing its PID. Kill the
        // anchored process group before std::Child::try_wait can reap it.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                self.pid,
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
        if unsafe { info.si_pid() } == self.pid as i32 {
            self.stop_after_root_exit()?;
            return Ok(true);
        }
        Ok(false)
    }

    #[cfg(unix)]
    fn stop_after_root_exit(&self) -> Result<(), String> {
        match self.stop() {
            Ok(()) => Ok(()),
            Err(error) => {
                // macOS reports EPERM for a process group containing only
                // zombies. The unreaped root still anchors the group, so
                // verify that no live member remains before reaping it.
                let mut system = sysinfo::System::new();
                system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                let live = system.processes().iter().any(|(pid, process)| {
                    pid.as_u32() != self.pid
                        && process.status() != sysinfo::ProcessStatus::Zombie
                        && unsafe { libc::getpgid(pid.as_u32() as i32) } == self.pid as i32
                });
                if live {
                    Err(error)
                } else {
                    Ok(())
                }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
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
        let guard = ProcessGuard::start(&child, logs.clone()).unwrap();
        let mut runner = super::super::Runner::default();
        runner.child = Some(child);
        runner.process_guard = Some(guard);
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
        let mut system = sysinfo::System::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let dead = system
                .process(sysinfo::Pid::from_u32(model))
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
        fs::remove_file(pidfile).unwrap();
    }
}
