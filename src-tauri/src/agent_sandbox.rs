//! Project-scoped shell execution. Unsupported or unavailable confinement is an
//! approval boundary; callers must never turn a failed sandbox into a silent
//! unrestricted retry.
use std::path::{Path, PathBuf};
use tokio::process::Command;
#[cfg(windows)]
#[path = "agent_sandbox_windows.rs"]
pub(crate) mod windows;

pub(crate) struct SandboxedCommand {
    pub(crate) command: Command,
}

/// Probe the exact confinement mechanism before deciding whether a command can
/// run without approval. Kernel features and platform policies can prevent
/// confinement even when the required APIs exist.
#[cfg(test)]
pub(crate) async fn project_shell_available(root: &Path) -> Result<(), String> {
    project_shell_available_roots(&[root.to_owned()]).await
}

pub(crate) async fn project_shell_available_roots(roots: &[PathBuf]) -> Result<(), String> {
    let roots = roots.to_vec();
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(move || windows::available_roots(&roots))
            .await
            .map_err(|e| format!("Windows project isolation check failed: {e}"))?
    }
    #[cfg(not(windows))]
    {
        let mut sandbox = tokio::task::spawn_blocking(move || prepare_project_shell_roots(&roots, ":"))
            .await
            .map_err(|error| format!("Cannot prepare project command sandbox: {error}"))??;
        sandbox
            .command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let output =
            tokio::time::timeout(std::time::Duration::from_secs(3), sandbox.command.output())
                .await
                .map_err(|_| "Project command sandbox took too long to start".to_owned())?
                .map_err(|error| format!("Project command sandbox is unavailable: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let detail: String = String::from_utf8_lossy(&output.stderr)
                .trim()
                .chars()
                .take(512)
                .collect();
            if detail.is_empty() {
                Err("Project command sandbox is unavailable on this system".into())
            } else {
                Err(format!("Project command sandbox is unavailable: {detail}"))
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn prepare_project_shell(
    root: &Path,
    command: &str,
) -> Result<SandboxedCommand, String> {
    prepare_project_shell_roots(&[root.to_owned()], command)
}

pub(crate) fn prepare_project_shell_roots(roots: &[PathBuf], command: &str) -> Result<SandboxedCommand, String> {
    if roots.is_empty() || roots.len() > 16 { return Err("Choose between 1 and 16 project folders for scoped commands".into()); }
    let mut verified = Vec::new();
    for root in roots {
        let root = root.canonicalize().map_err(|error| format!("Cannot access project folder: {error}"))?;
        if !root.is_dir() { return Err("Choose a project folder for scoped commands".into()); }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        check_project_links(&root)?;
        if !verified.contains(&root) { verified.push(root); }
    }
    prepare_platform_shell_roots(&verified, command)
}

/// A writable project alias to an inode linked outside the project would make
/// the outside name writable too. Do not present that as project confinement.
/// Link creation is denied inside both supported sandboxes.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn check_project_links(root: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    for (index, entry) in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .enumerate()
    {
        if index >= 100_000 {
            return Err("Project is too large to verify scoped command access".into());
        }
        let entry = entry.map_err(|_| "Cannot verify scoped command access to this project")?;
        if entry.file_type().is_file()
            && entry
                .metadata()
                .map_err(|_| "Cannot verify project file links")?
                .nlink()
                > 1
        {
            return Err("Project contains hard-linked files; this command needs approval".into());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn prepare_platform_shell_roots(roots: &[PathBuf], command: &str) -> Result<SandboxedCommand, String> {
    let executable = Path::new("/usr/bin/sandbox-exec");
    if !executable.is_file() {
        return Err("Project command sandbox is unavailable on this system".into());
    }
    let root = roots.first().ok_or("Choose a project folder for scoped commands")?;
    let mut definitions = Vec::new();
    let mut grants = String::new();
    for (index, path) in roots.iter().enumerate() {
        let path = path.to_str().ok_or("This project path cannot be used by the command sandbox")?;
        definitions.push(format!("LD_PROJECT_{index}={path}"));
        grants.push_str(&format!("(allow file-write* (subpath (param \"LD_PROJECT_{index}\")))\n"));
    }
    // Parameters are separate argv entries: project names are never interpolated
    // into executable policy syntax. Mach/IPC access and all network operations
    // remain denied, including connections to local agents and Unix sockets.
    const POLICY: &str = r#"(version 1)
(deny default)
(allow process-exec process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow file-read*)
(allow sysctl-read)
(allow file-write-data (require-all (literal "/dev/null") (vnode-type CHARACTER-DEVICE)))
(deny file-link)
"#;
    let mut process = Command::new(executable);
    for definition in definitions { process.args(["-D", &definition]); }
    process.args(["-p", &format!("{POLICY}{grants}")])
        .args(["/bin/sh", "-c", command]).current_dir(root);
    Ok(SandboxedCommand { command: process })
}

#[cfg(target_os = "linux")]
fn prepare_platform_shell_roots(roots: &[PathBuf], command: &str) -> Result<SandboxedCommand, String> {
    prepare_landlock_shell_roots(roots, command)
}

/// Landlock needs no privileged helper or user namespaces. This matters on
/// distributions that restrict unprivileged namespace setup through AppArmor.
#[cfg(target_os = "linux")]
fn prepare_landlock_shell_roots(roots: &[PathBuf], command: &str) -> Result<SandboxedCommand, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let root = roots.first().ok_or("Choose a project folder for scoped commands")?;
    let ruleset = linux_landlock_ruleset_roots(roots)?;
    let filter = linux_filter()?;
    let mut process = Command::new("/bin/sh");
    process.args(["-c", command]).current_dir(root);
    unsafe {
        process.as_std_mut().pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == -1
                || libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) == -1
                // Never pass unrelated GUI descriptors through to the command.
                || libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 4u32) == -1
            {
                return Err(std::io::Error::last_os_error());
            }
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_ptr().cast_mut(),
            };
            if libc::prctl(libc::PR_SET_SECCOMP, 2, &program as *const libc::sock_fprog) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(SandboxedCommand { command: process })
}

#[cfg(target_os = "linux")]
fn linux_landlock_ruleset_roots(roots: &[PathBuf]) -> Result<std::fs::File, String> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    #[repr(C)]
    struct Ruleset {
        handled_access_fs: u64,
    }
    #[repr(C, packed)]
    struct PathBeneath {
        allowed_access: u64,
        parent_fd: i32,
    }
    const WRITE_FILE: u64 = 1 << 1;
    const TRUNCATE: u64 = 1 << 14;
    // All ABI v3 mutations: write, remove, create, cross-directory rename/link,
    // and truncate. Reads/executes are deliberately not handled, hence allowed.
    const WRITE_ACCESS: u64 = WRITE_FILE | (((1 << 15) - 1) & !((1 << 4) - 1));
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<Ruleset>(),
            0usize,
            1u32,
        )
    };
    if abi < 3 {
        return Err("Project command sandbox requires Landlock ABI 3 or newer".into());
    }
    let attributes = Ruleset {
        handled_access_fs: WRITE_ACCESS,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attributes,
            std::mem::size_of::<Ruleset>(),
            0u32,
        )
    };
    if fd < 0 {
        return Err(format!(
            "Cannot create project command restrictions: {}",
            std::io::Error::last_os_error()
        ));
    }
    let ruleset = unsafe { std::fs::File::from_raw_fd(fd as i32) };
    for (path, allowed_access) in roots.iter().map(|path| (path.as_path(), WRITE_ACCESS))
        .chain(std::iter::once((Path::new("/dev/null"), WRITE_FILE | TRUNCATE))) {
        let directory = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| format!("Cannot prepare project access: {error}"))?;
        let rule = PathBeneath {
            allowed_access,
            parent_fd: directory.as_raw_fd(),
        };
        if unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                ruleset.as_raw_fd(),
                1u32,
                &rule,
                0u32,
            )
        } == -1
        {
            return Err(format!(
                "Cannot restrict project command access: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(ruleset)
}

#[cfg(target_os = "windows")]
fn prepare_platform_shell_roots(_roots: &[PathBuf], _command: &str) -> Result<SandboxedCommand, String> {
    Err(
        "Project command isolation is not yet available in this Windows app; approval is required"
            .into(),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn prepare_platform_shell_roots(_roots: &[PathBuf], _command: &str) -> Result<SandboxedCommand, String> {
    Err("Project command confinement is unavailable on this system; approval is required".into())
}

#[cfg(target_os = "linux")]
fn linux_filter() -> Result<Vec<libc::sock_filter>, String> {
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    return Err("Project command restrictions are unavailable on this CPU".into());
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
        const EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
        const SET: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
        const RETURN: u16 = 0x06;
        const ALLOW: u32 = 0x7fff_0000;
        const KILL: u32 = 0x8000_0000;
        const DENY: u32 = 0x0005_0000 | libc::EPERM as u32;
        let statement = |code, k| libc::sock_filter {
            code,
            jt: 0,
            jf: 0,
            k,
        };
        let jump = |code, k, jt, jf| libc::sock_filter { code, jt, jf, k };
        let mut filter = vec![
            statement(LOAD, 4), // seccomp_data.arch
            jump(EQUAL, ARCH, 1, 0),
            statement(RETURN, KILL),
            statement(LOAD, 0), // seccomp_data.nr
        ];
        #[cfg(target_arch = "x86_64")]
        filter.extend([
            jump(SET, 0x4000_0000, 0, 1), // Reject the x32 syscall ABI.
            statement(RETURN, DENY),
        ]);
        // clone3's pointer argument cannot be inspected by classic BPF. ENOSYS
        // lets standard libraries fall back to clone, whose flags are checked.
        filter.extend([
            jump(EQUAL, libc::SYS_clone3 as u32, 0, 1),
            statement(RETURN, 0x0005_0000 | libc::ENOSYS as u32),
            jump(EQUAL, libc::SYS_clone as u32, 0, 4),
            statement(LOAD, 16), // seccomp_data.args[0], low word
            jump(
                SET,
                (libc::CLONE_NEWNS
                    | libc::CLONE_NEWUSER
                    | libc::CLONE_NEWPID
                    | libc::CLONE_NEWNET
                    | libc::CLONE_NEWUTS
                    | libc::CLONE_NEWIPC
                    | libc::CLONE_NEWCGROUP
                    | libc::CLONE_PTRACE
                    | libc::CLONE_UNTRACED) as u32,
                0,
                1,
            ),
            statement(RETURN, DENY),
            statement(LOAD, 0),
        ]);
        let denied = [
            libc::SYS_socket,
            libc::SYS_socketpair,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_sendto,
            libc::SYS_sendmsg,
            libc::SYS_sendmmsg,
            libc::SYS_ptrace,
            libc::SYS_kill,
            libc::SYS_tkill,
            libc::SYS_tgkill,
            libc::SYS_pidfd_send_signal,
            libc::SYS_rt_sigqueueinfo,
            libc::SYS_rt_tgsigqueueinfo,
            libc::SYS_setsid,
            libc::SYS_setpgid,
            libc::SYS_ioctl,
            libc::SYS_shmget,
            libc::SYS_shmat,
            libc::SYS_shmctl,
            libc::SYS_semget,
            libc::SYS_semop,
            libc::SYS_semctl,
            libc::SYS_semtimedop,
            libc::SYS_msgget,
            libc::SYS_msgsnd,
            libc::SYS_msgrcv,
            libc::SYS_msgctl,
            // Landlock ABI 3 mediates content mutations, but not these metadata
            // operations. Keep them denied rather than making host files mutable.
            libc::SYS_fchmod,
            libc::SYS_fchmodat,
            libc::SYS_fchmodat2,
            libc::SYS_fchown,
            libc::SYS_fchownat,
            libc::SYS_utimensat,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_fsetxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
            libc::SYS_fremovexattr,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_pidfd_getfd,
            libc::SYS_open_by_handle_at,
            libc::SYS_name_to_handle_at,
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_pivot_root,
            libc::SYS_move_mount,
            libc::SYS_open_tree,
            libc::SYS_fsopen,
            libc::SYS_fsconfig,
            libc::SYS_fsmount,
            libc::SYS_mount_setattr,
            libc::SYS_setns,
            libc::SYS_unshare,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_keyctl,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
            libc::SYS_linkat,
            libc::SYS_mknodat,
        ];
        for syscall in denied {
            filter.push(jump(EQUAL, syscall as u32, 0, 1));
            filter.push(statement(RETURN, DENY));
        }
        // AArch64 has only the *at forms; the older entry points exist on x86.
        #[cfg(target_arch = "x86_64")]
        for syscall in [
            libc::SYS_link,
            libc::SYS_mknod,
            libc::SYS_chmod,
            libc::SYS_chown,
            libc::SYS_lchown,
            libc::SYS_utime,
            libc::SYS_utimes,
            libc::SYS_futimesat,
        ] {
            filter.push(jump(EQUAL, syscall as u32, 0, 1));
            filter.push(statement(RETURN, DENY));
        }
        filter.push(statement(RETURN, ALLOW));
        Ok(filter)
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            // Darwin's per-user temporary directory can already exceed the
            // Unix socket path limit before a socket filename is appended.
            #[cfg(target_os = "macos")]
            let directory = PathBuf::from("/tmp");
            // Use a real host path outside the selected project for read tests.
            #[cfg(target_os = "linux")]
            let directory = PathBuf::from("/var/tmp");
            let path = directory.join(format!("h-studio-sandbox-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[cfg(unix)]
    fn shell_quote(path: &Path) -> String {
        format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
    }

    async fn sandbox_available_or_skip(root: &Path) -> bool {
        match project_shell_available(root).await {
            Ok(()) => true,
            Err(reason) => {
                assert_ne!(
                    std::env::var("REQUIRE_PROJECT_SANDBOX").as_deref(),
                    Ok("1"),
                    "The native sandbox is required for this test run: {reason}"
                );
                eprintln!("Scoped shell unavailable; caller must request approval: {reason}");
                false
            }
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn scoped_shell_allows_project_writes_and_global_reads_but_denies_escape() {
        let project = Temp::new();
        let outside = Temp::new();
        std::fs::write(outside.0.join("readable"), "outside-read").unwrap();
        std::os::unix::fs::symlink(&outside.0, project.0.join("external-link")).unwrap();
        if !sandbox_available_or_skip(&project.0).await {
            return;
        }
        let command = format!(
            "cat {} || exit 10; printf project-write > local || exit 11; if printf denied > {}; then exit 12; fi; if printf denied > external-link/escaped; then exit 13; fi; test ! -e {} || exit 14; printf sandbox-complete",
            shell_quote(&outside.0.join("readable")),
            shell_quote(&outside.0.join("escaped")),
            shell_quote(&outside.0.join("escaped")),
        );
        let mut sandbox = prepare_project_shell(&project.0, &command).unwrap();
        let output = sandbox.command.output().await.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("outside-read"));
        assert!(text.contains("sandbox-complete"));
        assert_eq!(
            std::fs::read_to_string(project.0.join("local")).unwrap(),
            "project-write"
        );
        assert!(!outside.0.join("escaped").exists());
    }

    #[tokio::test]
    async fn project_names_are_arguments_not_executable_policy() {
        let directory = Temp::new();
        let root = directory.0.join("project with 'quotes' and (parentheses)");
        std::fs::create_dir(&root).unwrap();
        if !sandbox_available_or_skip(&root).await {
            return;
        }
        let mut sandbox = prepare_project_shell(&root, "printf safely > written").unwrap();
        let output = sandbox.command.output().await.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.join("written")).unwrap(),
            "safely"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn scoped_shell_cannot_create_hardlinks_or_reuse_existing_ones() {
        let project = Temp::new();
        let outside = Temp::new();
        let file = outside.0.join("original");
        std::fs::write(&file, "original").unwrap();
        if sandbox_available_or_skip(&project.0).await {
            let command = format!(
                "ln {} linked && printf changed > linked",
                shell_quote(&file)
            );
            let mut sandbox = prepare_project_shell(&project.0, &command).unwrap();
            let output = sandbox.command.output().await.unwrap();
            assert!(!output.status.success());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
        }
        std::fs::hard_link(&file, project.0.join("already-linked")).unwrap();
        assert!(prepare_project_shell(&project.0, "printf changed > already-linked").is_err());
        assert!(project_shell_available(&project.0).await.is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn scoped_shell_blocks_internet_loopback_and_unix_sockets() {
        let project = Temp::new();
        if !sandbox_available_or_skip(&project.0).await {
            return;
        }
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        tcp.set_nonblocking(true).unwrap();
        let socket_path = project.0.join("listener.sock");
        let unix = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
        unix.set_nonblocking(true).unwrap();
        let command = format!(
            "if /usr/bin/curl --noproxy '*' --max-time 1 --silent http://127.0.0.1:{port}; then exit 21; fi; if /usr/bin/curl --noproxy '*' --max-time 1 --silent --unix-socket {} http://localhost; then exit 22; fi; if /usr/bin/curl --noproxy '*' --max-time 1 --silent https://example.com; then exit 23; fi; printf no-network",
            shell_quote(&socket_path),
        );
        if !Path::new("/usr/bin/curl").is_file() {
            return;
        }
        let mut sandbox = prepare_project_shell(&project.0, &command).unwrap();
        let output = sandbox.command.output().await.unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("no-network"));
        assert!(
            matches!(tcp.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
        assert!(
            matches!(unix.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
    }

    #[tokio::test]
    async fn scoped_shell_cannot_signal_host_processes_or_change_outside_metadata() {
        use std::os::unix::fs::PermissionsExt;
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let project = Temp::new();
        let outside = Temp::new();
        if !sandbox_available_or_skip(&project.0).await {
            return;
        }
        let file = outside.0.join("original");
        let empty = outside.0.join("empty");
        std::fs::write(&file, "original").unwrap();
        std::fs::create_dir(&empty).unwrap();
        let before = std::fs::metadata(&file).unwrap();
        let mut child = Child(
            std::process::Command::new("/bin/sleep")
                .arg("10")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let command = format!(
            "if kill -TERM {}; then exit 41; fi; if chmod 000 {}; then exit 42; fi; if touch -m {}; then exit 43; fi; if rmdir {}; then exit 44; fi; printf host-unchanged",
            child.0.id(), shell_quote(&file), shell_quote(&file), shell_quote(&empty),
        );
        let mut sandbox = prepare_project_shell(&project.0, &command).unwrap();
        let output = sandbox.command.output().await.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("host-unchanged"));
        assert!(child.0.try_wait().unwrap().is_none());
        let after = std::fs::metadata(&file).unwrap();
        assert_eq!(before.permissions().mode(), after.permissions().mode());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        assert!(empty.is_dir());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn scoped_linux_shell_cannot_detach_from_its_process_group() {
        let project = Temp::new();
        if !sandbox_available_or_skip(&project.0).await || !Path::new("/usr/bin/python3").is_file()
        {
            return;
        }
        let mut sandbox =
            prepare_project_shell(&project.0, "/usr/bin/python3 -c 'import os; os.setsid()'")
                .unwrap();
        let output = sandbox.command.output().await.unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Operation not permitted"));
    }
}
