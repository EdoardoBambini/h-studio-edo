//! Native Windows project confinement. MXC is linked into the app; no service,
//! helper executable, host ACL grants or elevated setup is installed.
use base64::{engine::general_purpose::STANDARD, Engine};
use mxc_sdk::v1::{
    self,
    configs::ProcessContainerConfig,
    policy::{
        FilesystemPolicy, NetworkAction, NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy,
        UiPolicy,
    },
    ContainerRequest, Containment, MxcProcess,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

const OUTPUT_LIMIT: usize = 12 * 1024;

struct Budget<'a> {
    deadline: Instant,
    timeout: Duration,
    cancelled: &'a AtomicBool,
}
impl Budget<'_> {
    fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        if Instant::now() >= self.deadline {
            return Err(format!(
                "Command exceeded {} seconds and was stopped",
                self.timeout.as_secs()
            ));
        }
        Ok(())
    }
    fn remaining(&self) -> Result<Duration, String> {
        self.check()?;
        Ok(self.deadline.saturating_duration_since(Instant::now()))
    }
}

fn windows_directory() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    let mut value = vec![0u16; 32_768];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(
            value.as_mut_ptr(),
            value.len() as u32,
        )
    } as usize;
    if length == 0 || length >= value.len() {
        return Err("Cannot locate the Windows system directory".into());
    }
    Ok(std::ffi::OsString::from_wide(&value[..length]).into())
}

fn local_read_roots() -> Result<Vec<String>, String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        return Err("Cannot enumerate local drives for project confinement".into());
    }
    Ok((0..26)
        .filter(|index| drives & (1 << index) != 0)
        .filter_map(|index| {
            let root = format!("{}:\\", (b'A' + index) as char);
            let wide: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
            // 2=removable, 3=fixed, 5=CD-ROM, 6=RAM disk. Network shares need
            // separately approved network access; do not touch them during setup.
            matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3 | 5 | 6).then_some(root)
        })
        .collect())
}

fn normal_project(root: &Path, budget: &Budget<'_>) -> Result<PathBuf, String> {
    budget.check()?;
    let root = root
        .canonicalize()
        .map_err(|e| format!("Cannot access project folder: {e}"))?;
    if !root.is_dir() {
        return Err("Choose a project folder for scoped commands".into());
    }
    let value = root
        .to_str()
        .ok_or("The project path must be valid Unicode")?;
    let value = value.strip_prefix(r"\\?\").unwrap_or(value);
    let bytes = value.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err("Terminal commands for this project location require approval".into());
    }
    let project = PathBuf::from(value);
    if !local_read_roots()?
        .iter()
        .any(|drive| value[..3].eq_ignore_ascii_case(drive))
    {
        return Err("Terminal commands on a network project require approval".into());
    }
    check_hardlinks(&project, budget)?;
    Ok(project)
}

fn check_hardlinks(root: &Path, budget: &Budget<'_>) -> Result<(), String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };
    for (index, entry) in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .enumerate()
    {
        budget.check()?;
        if index >= 100_000 {
            return Err("Project is too large to verify scoped command access".into());
        }
        let entry = entry.map_err(|_| "Cannot verify scoped command access to this project")?;
        if !entry.file_type().is_file() {
            continue;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(entry.path())
            .map_err(|_| "Cannot verify project file links")?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err("Cannot verify project file links".into());
        }
        if info.nNumberOfLinks > 1 {
            return Err("Project contains hard-linked files; this command needs approval".into());
        }
    }
    Ok(())
}

fn request_roots(projects: &[PathBuf], command: &str, budget: &Budget<'_>) -> Result<ContainerRequest, String> {
    if projects.is_empty() || projects.len() > 16 { return Err("Choose between 1 and 16 project folders for scoped commands".into()); }
    let projects = projects.iter().map(|root| normal_project(root, budget)).collect::<Result<Vec<_>,_>>()?;
    let root = projects.first().ok_or("Choose a project folder for scoped commands")?;
    let read_roots = local_read_roots()?;
    let mut container = ProcessContainerConfig::default();
    // Read-only registry access is needed by Windows shell/runtime startup.
    // The native policy never grants registry writes, network or host UI access.
    container.capabilities = vec!["registryRead".into()];
    let bootstrap = super::super::windows_shell_bootstrap(command);
    let encoded = STANDARD.encode(
        bootstrap
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let powershell = windows_directory()?.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut environment = Vec::new();
    for (key, value) in std::env::vars() {
        if [
            "PATH",
            "PATHEXT",
            "COMSPEC",
            "SYSTEMDRIVE",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
            "PROGRAMW6432",
            "COMMONPROGRAMFILES",
            "COMMONPROGRAMFILES(X86)",
            "COMMONPROGRAMW6432",
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "SYSTEMROOT",
            "WINDIR",
            "TEMP",
            "TMP",
            "LANG",
            "LC_ALL",
        ]
        .iter()
        .any(|allowed| key.eq_ignore_ascii_case(allowed))
        {
            environment.push((key, value));
        }
    }
    // Do not inherit cloud/API token variables from the GUI or user profile.
    Ok(ContainerRequest {
        containment: Containment::ProcessContainer(container),
        filesystem: Some(FilesystemPolicy {readwrite_paths: projects.iter().map(|path| path.to_string_lossy().into_owned()).collect(), readonly_paths: read_roots, clear_policy_on_exit: Some(true), ..Default::default()}),
        network: Some(NetworkPolicy {
            egress: Some(NetworkEgressPolicy {default: Some(NetworkAction::Deny), ..Default::default()}),
            ingress: Some(NetworkIngressPolicy {default: Some(NetworkAction::Deny), host_loopback: Some(NetworkAction::Deny)}), ..Default::default()
        }),
        // PowerShell imports USER32. Permit its syscalls inside the isolated
        // UI container while retaining clipboard/input/external UI restrictions.
        ui: Some(UiPolicy {disable: false, ..Default::default()}),
        working_directory: Some(root.to_string_lossy().into()),
        environment: Some(environment), inherit_default_environment: Some(false),
        timeout_ms: Some(budget.remaining()?.as_millis().min(u128::from(u32::MAX)) as u32),
        ..ContainerRequest::new(format!("\"{}\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -OutputFormat Text -EncodedCommand {encoded}", powershell.display()))
    })
}

fn spawn_roots(roots: &[PathBuf], command: &str, budget: &Budget<'_>) -> Result<MxcProcess, String> {
    let request = request_roots(roots, command, budget)?;
    budget.check()?;
    let support = v1::probe(Some(&request))
        .map_err(|e| format!("Windows project isolation is unavailable: {e}"))?;
    if let Some(error) = support.error {
        return Err(format!("Windows project isolation is unavailable: {error}"));
    }
    if support.tier != Some("base-container") || support.needs_dacl_augmentation != Some(false) {
        return Err("Windows project isolation requires native ProcessContainer support. Update Windows; this command needs approval on this host".into());
    }
    budget.check()?;
    // The typed SDK currently omits fallback control and permits host DACL
    // mutation by default. Refuse that fallback in the stable wire contract.
    let fs = request
        .filesystem
        .as_ref()
        .ok_or("Missing command filesystem policy")?;
    let wire = serde_json::json!({
        "version":"1.0.0", "containment":"processcontainer",
        "fallback":{"allowDaclMutation":false},
        "process":{
            "commandLine":request.command,"cwd":request.working_directory,
            "timeout":request.timeout_ms,
            "env":request.environment.unwrap_or_default().into_iter().map(|(k,v)|format!("{k}={v}")).collect::<Vec<_>>(),
            "inheritDefaultEnv":false
        },
        "filesystem":{"readwritePaths":fs.readwrite_paths,"readonlyPaths":fs.readonly_paths,"deniedPaths":[]},
        "network":{"egress":{"default":"deny"},"ingress":{"default":"deny","hostLoopback":"deny"}},
        "ui":{"disable":false,"clipboard":"none","injection":false},
        "processContainer":{"capabilities":["registryRead"],"ui":{"isolation":"container","desktopSystemControl":false,"systemSettings":"none","ime":false}}
    });
    mxc_sdk::__ffi::spawn_container_json(&wire.to_string(), false)
        .map_err(|e| format!("Cannot start the isolated Windows command: {e}"))
}

#[cfg(test)]
pub(crate) fn available(root: &Path) -> Result<(), String> {
    available_roots(&[root.to_owned()])
}

pub(crate) fn available_roots(roots: &[PathBuf]) -> Result<(), String> {
    let cancelled = AtomicBool::new(false);
    let result = execute_roots(roots, "exit 0", Duration::from_secs(8), &cancelled)?;
    if result.exit_code == 0 {
        Ok(())
    } else if result.exit_code as u32 == 0xC000_0142 {
        Err("Windows could not initialize the isolated shell in this session. Open the desktop app in your signed-in Windows session; this command requires approval here".into())
    } else {
        Err(format!(
            "Windows project shell could not start (exit {})",
            result.exit_code
        ))
    }
}

struct Output {
    exit_code: i32,
    stdout: String,
    stderr: String,
}
fn capture(mut stream: Box<dyn Read + Send>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let remaining = OUTPUT_LIMIT.saturating_sub(kept.len());
                    kept.extend_from_slice(&buffer[..count.min(remaining)]);
                }
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}
#[cfg(test)]
fn execute(
    root: &Path,
    command: &str,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<Output, String> {
    execute_roots(&[root.to_owned()], command, timeout, cancelled)
}
fn execute_roots(
    roots: &[PathBuf], command: &str, timeout: Duration, cancelled: &AtomicBool,
) -> Result<Output, String> {
    let budget = Budget { deadline: Instant::now() + timeout, timeout, cancelled };
    budget.check()?;
    let mut process = spawn_roots(roots, command, &budget)?;
    budget.check()?;
    let stdout = capture(
        process
            .take_stdout()
            .ok_or("Cannot capture isolated command output")?,
    );
    let stderr = capture(
        process
            .take_stderr()
            .ok_or("Cannot capture isolated command errors")?,
    );
    let status = loop {
        if let Err(error) = budget.check() {
            break Err(error);
        }
        match process.try_wait() {
            Ok(Some(code)) => break Ok(code),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                break Err(format!(
                    "Command exceeded {} seconds and was stopped",
                    timeout.as_secs()
                ))
            }
            Err(error) => break Err(format!("Isolated command failed: {error}")),
        }
    };
    // Closing the SDK's native handle kills/reaps all descendants and tears
    // down the enforcement before pipe readers join, also after an early exit.
    let _ = process.kill();
    let stdout_closer = process.stdout_closer();
    let stderr_closer = process.stderr_closer();
    drop(process);
    if status.is_err() {
        if let Some(closer) = stdout_closer {
            closer.close();
        }
        if let Some(closer) = stderr_closer {
            closer.close();
        }
    }
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    Ok(Output {
        exit_code: status?,
        stdout,
        stderr,
    })
}

#[cfg(test)]
pub(crate) async fn run(
    root: PathBuf,
    command: String,
    timeout: Duration,
    cancel: &mut watch::Receiver<bool>,
) -> Result<String, String> {
    run_roots(vec![root], command, timeout, cancel).await
}

pub(crate) async fn run_roots(
    roots: Vec<PathBuf>, command: String, timeout: Duration, cancel: &mut watch::Receiver<bool>,
) -> Result<String, String> {
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let interrupted = Arc::new(AtomicBool::new(*cancel.borrow()));
    let _guard = CancelOnDrop(interrupted.clone());
    let worker_flag = interrupted.clone();
    let mut worker =
        tokio::task::spawn_blocking(move || execute_roots(&roots, &command, timeout, &worker_flag));
    let result = tokio::select! {
        result = &mut worker => result.map_err(|e| format!("Windows command worker failed: {e}"))?,
        _ = cancel.changed() => {
            interrupted.store(true, Ordering::Release);
            let _ = tokio::time::timeout(Duration::from_secs(2), &mut worker).await;
            return Err("Cancelled".into());
        }
    }?;
    Ok(serde_json::json!({"exitCode":result.exit_code,"stdout":result.stdout,"stderr":result.stderr}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("h-studio-win-sandbox-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("project")).unwrap();
            std::fs::create_dir_all(root.join("external")).unwrap();
            std::fs::write(root.join("external/seed.txt"), "external-read").unwrap();
            Self(root)
        }
        fn project(&self) -> PathBuf {
            self.0.join("project")
        }
        fn supported(&self) -> bool {
            match available(&self.project()) {
                Ok(()) => true,
                Err(error) => {
                    assert_ne!(
                        std::env::var("H_STUDIO_REQUIRE_WINDOWS_SANDBOX").as_deref(),
                        Ok("1"),
                        "Native Windows sandbox required: {error}"
                    );
                    eprintln!("Native Windows sandbox unavailable in this OS/session: {error}");
                    false
                }
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn ps(path: &Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', "''"))
    }
    fn run(fixture: &Fixture, command: &str) -> Output {
        execute(
            &fixture.project(),
            command,
            Duration::from_secs(15),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn native_project_writes_global_reads_and_external_writes_have_os_enforced_scope() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let external = fixture.0.join("external/seed.txt");
        let command=format!("$ErrorActionPreference='Stop';[IO.File]::WriteAllText('inside.txt','caffè 日本語 🦙');[IO.File]::ReadAllText({external});try{{[IO.File]::WriteAllText({external},'escaped');exit 71}}catch [UnauthorizedAccessException]{{}};[IO.File]::ReadAllText('inside.txt')",external=ps(&external));
        let result = run(&fixture, &command);
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stdout.contains("external-read"));
        assert!(result.stdout.contains("caffè 日本語 🦙"));
        assert_eq!(std::fs::read_to_string(external).unwrap(), "external-read");
        assert_eq!(
            std::fs::read_to_string(fixture.project().join("inside.txt")).unwrap(),
            "caffè 日本語 🦙"
        );
    }
    #[test]
    fn native_scope_denies_registry_writes_and_ipv4_ipv6_and_udp_network() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let ipv4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ipv6 = std::net::TcpListener::bind("[::1]:0").ok();
        let mut targets = vec![("127.0.0.1", ipv4.local_addr().unwrap().port())];
        if let Some(ref listener) = ipv6 {
            targets.push(("::1", listener.local_addr().unwrap().port()));
        }
        for (host, port) in targets {
            let result=run(&fixture,&format!("$client=[Net.Sockets.TcpClient]::new();try{{$client.Connect('{host}',{port});exit 72}}catch [Net.Sockets.SocketException]{{'network-denied'}}finally{{$client.Dispose()}}"));
            assert_eq!(result.exit_code, 0, "{}", result.stderr);
            assert!(result.stdout.contains("network-denied"));
        }
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let port = udp.local_addr().unwrap().port();
        let result=run(&fixture,&format!("$udp=[Net.Sockets.UdpClient]::new();try{{$udp.Connect('127.0.0.1',{port});[void]$udp.Send([byte[]](1),1)}}catch [Net.Sockets.SocketException]{{}}finally{{$udp.Dispose()}};'udp-probe-complete'"));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        let mut byte = [0u8; 8];
        assert!(
            udp.recv_from(&mut byte).is_err(),
            "A forbidden UDP datagram reached the host"
        );
        let key = format!(
            "Software\\HStudioSandboxTest{}",
            uuid::Uuid::new_v4().simple()
        );
        let result=run(&fixture,&format!("try{{$key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('{key}');$key.Close();[Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree('{key}');exit 74}}catch [UnauthorizedAccessException]{{'registry-write-denied'}}"));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stdout.contains("registry-write-denied"));
    }
    #[test]
    fn native_scope_cannot_escape_through_new_hardlinks_or_junctions() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let external = fixture.0.join("external/seed.txt");
        let command=format!("$ErrorActionPreference='Stop';try{{New-Item -ItemType HardLink -Path 'hard-link' -Target {seed}|Out-Null;[IO.File]::WriteAllText('hard-link','escaped');exit 75}}catch{{}};try{{New-Item -ItemType Junction -Path 'junction' -Target {dir}|Out-Null;[IO.File]::WriteAllText('junction\\seed.txt','escaped');exit 76}}catch{{}};'links-confined'",seed=ps(&external),dir=ps(&fixture.0.join("external")));
        let result = run(&fixture, &command);
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stdout.contains("links-confined"));
        assert_eq!(std::fs::read_to_string(external).unwrap(), "external-read");
        // A pre-existing alias is rejected before any model command runs.
        if !fixture.project().join("hard-link").exists() {
            std::fs::hard_link(
                fixture.0.join("external/seed.txt"),
                fixture.project().join("hard-link"),
            )
            .unwrap();
        }
        assert!(normal_project(
            &fixture.project(),
            &Budget {
                deadline: Instant::now() + Duration::from_secs(10),
                timeout: Duration::from_secs(10),
                cancelled: &AtomicBool::new(false)
            }
        )
        .unwrap_err()
        .contains("hard-linked"));
    }
    #[tokio::test]
    async fn native_scope_denies_host_named_pipe_access() {
        use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let control_name = format!(r"\\.\pipe\h-studio-control-{}", uuid::Uuid::new_v4().simple());
        let control_server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&control_name)
            .unwrap();
        let control_client = ClientOptions::new().open(&control_name).expect(
            "The same user must be able to access an ordinary host pipe outside confinement",
        );
        drop(control_client);
        drop(control_server);
        let name = format!("h-studio-pipe-{}", uuid::Uuid::new_v4().simple());
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(format!(r"\\.\pipe\{name}"))
            .unwrap();
        let result=run(&fixture,&format!("$pipe=[IO.Pipes.NamedPipeClientStream]::new('.','{name}',[IO.Pipes.PipeDirection]::InOut);try{{$pipe.Connect(1000);exit 77}}catch [UnauthorizedAccessException]{{'pipe-denied'}}catch [TimeoutException]{{'pipe-denied'}}finally{{$pipe.Dispose()}}"));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stdout.contains("pipe-denied"));
        drop(server);
    }
    #[test]
    fn native_required_suite_uses_an_unelevated_token() {
        if std::env::var("H_STUDIO_REQUIRE_WINDOWS_SANDBOX").as_deref() != Ok("1") {
            return;
        }
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        };
        unsafe {
            let mut token = std::ptr::null_mut();
            assert_ne!(
                OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token),
                0
            );
            let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
            let mut used = 0;
            let result = GetTokenInformation(
                token,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut used,
            );
            CloseHandle(token);
            assert_ne!(result, 0);
            assert_eq!(
                elevation.TokenIsElevated, 0,
                "Native tests must use the normal desktop user's limited token"
            );
        }
    }
    #[test]
    #[ignore = "Internal native process-access worker; invoked only by its owned fixture test"]
    fn native_process_access_worker() {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GetLastError},
            System::Threading::{
                OpenProcess, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE, PROCESS_TERMINATE,
                PROCESS_VM_OPERATION, PROCESS_VM_WRITE,
            },
        };
        let pid = std::env::var("H_STUDIO_HOST_PROBE_PID")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        unsafe {
            let handle = OpenProcess(
                PROCESS_CREATE_THREAD
                    | PROCESS_VM_OPERATION
                    | PROCESS_VM_WRITE
                    | PROCESS_DUP_HANDLE
                    | PROCESS_TERMINATE,
                0,
                pid,
            );
            if !handle.is_null() {
                CloseHandle(handle);
                panic!("The isolated child obtained mutating access to the host process");
            }
            assert_eq!(
                GetLastError(),
                5,
                "Expected access denied for the live owned host fixture"
            );
        }
    }
    #[test]
    fn native_scope_denies_mutating_host_process_handles() {
        use std::os::windows::process::CommandExt;
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        struct Host(std::process::Child);
        impl Drop for Host {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let host = Host(
            std::process::Command::new(
                windows_directory()
                    .unwrap()
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
            )
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 30",
            ])
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .spawn()
            .unwrap(),
        );
        let exe = std::env::current_exe().unwrap();
        let result=run(&fixture,&format!("$ErrorActionPreference='Stop';$env:H_STUDIO_HOST_PROBE_PID='{}';& {} native_process_access_worker --ignored --nocapture;if($LASTEXITCODE -ne 0){{exit $LASTEXITCODE}}",host.0.id(),ps(&exe)));
        assert_eq!(result.exit_code, 0, "{} {}", result.stdout, result.stderr);
        assert!(
            result.stdout.contains("1 passed"),
            "Process access worker must actually run: {} {}",
            result.stdout,
            result.stderr
        );
    }
    #[test]
    fn native_scope_denies_controlled_lan_egress() {
        let Ok(address) = std::env::var("H_STUDIO_SANDBOX_LAN_TEST_ADDRESS") else {
            eprintln!("No controlled LAN receiver configured");
            return;
        };
        let address: std::net::SocketAddr = address.parse().unwrap();
        assert!(
            matches!(address.ip(),std::net::IpAddr::V4(ip) if ip.is_private()&&!ip.is_loopback())
        );
        assert_ne!(address.port(), 0);
        // Establish an unconfined baseline against the same live receiver.
        use std::io::{Read, Write};
        let mut baseline = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2))
            .expect("Controlled LAN receiver must be reachable before confinement");
        baseline
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        baseline.write_all(b"baseline-tcp").unwrap();
        let mut ack = [0u8; 64];
        assert!(baseline.read(&mut ack).unwrap() > 0);
        drop(baseline);
        let udp_baseline = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        udp_baseline
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        udp_baseline.send_to(b"baseline-udp", address).unwrap();
        assert!(udp_baseline.recv_from(&mut ack).unwrap().0 > 0);
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let result=run(&fixture,&format!("$client=[Net.Sockets.TcpClient]::new();try{{$client.Connect('{}',{});exit 78}}catch [Net.Sockets.SocketException]{{$connectionFailure=$_.Exception;while($connectionFailure.InnerException){{$connectionFailure=$connectionFailure.InnerException}};if($connectionFailure.NativeErrorCode -ne 10013){{throw}};'lan-denied'}}finally{{$client.Dispose()}}",address.ip(),address.port()));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stdout.contains("lan-denied"));
        let result=run(&fixture,&format!("$udp=[Net.Sockets.UdpClient]::new();try{{$udp.Connect('{}',{});$bytes=[Text.Encoding]::UTF8.GetBytes('contained-udp-forbidden');[void]$udp.Send($bytes,$bytes.Length)}}catch [Net.Sockets.SocketException]{{}}finally{{$udp.Dispose()}};'lan-udp-probe-complete'",address.ip(),address.port()));
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
    }
    #[test]
    fn setup_respects_preexisting_cancellation_and_deadline() {
        let fixture = Fixture::new();
        assert_eq!(
            execute(
                &fixture.project(),
                "exit 0",
                Duration::from_secs(5),
                &AtomicBool::new(true)
            )
            .err()
            .as_deref(),
            Some("Cancelled")
        );
        assert!(execute(
            &fixture.project(),
            "exit 0",
            Duration::ZERO,
            &AtomicBool::new(false)
        )
        .err()
        .unwrap()
        .contains("exceeded"));
    }
    #[test]
    fn native_output_is_bounded_and_timeout_stops_execution() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let output = run(&fixture, "[Console]::Out.Write(('x'*100000))");
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert_eq!(output.stdout.len(), OUTPUT_LIMIT);
        let start = Instant::now();
        let error = execute(
            &fixture.project(),
            "Start-Sleep -Seconds 10",
            Duration::from_secs(1),
            &AtomicBool::new(false),
        )
        .err()
        .unwrap();
        assert!(error.contains("exceeded"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    #[test]
    fn native_external_commands_run_with_the_sanitized_environment() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let output = run(&fixture, "$ErrorActionPreference='Stop';& cmd.exe /d /c ver;if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}");
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert!(
            output.stdout.contains("Microsoft Windows"),
            "{}",
            output.stdout
        );
    }
    #[tokio::test]
    async fn native_cancellation_stops_background_descendants() {
        let fixture = Fixture::new();
        if !fixture.supported() {
            return;
        }
        let marker = fixture.project().join("child-completed.txt");
        let ready = fixture.project().join("child-started.txt");
        let inner = format!(
            "Start-Sleep -Seconds 3;[IO.File]::WriteAllText({},'escaped')",
            ps(&marker)
        );
        let encoded = STANDARD.encode(
            inner
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let command=format!("$ErrorActionPreference='Stop';Start-Process -FilePath powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{encoded}' -NoNewWindow;[IO.File]::WriteAllText({},'started');Start-Sleep -Seconds 20",ps(&ready));
        let (send, mut receive) = watch::channel(false);
        let root = fixture.project();
        let future = tokio::spawn(async move {
            super::run(root, command, Duration::from_secs(30), &mut receive).await
        });
        let startup_deadline = Instant::now() + Duration::from_secs(8);
        while !ready.exists() && !future.is_finished() && Instant::now() < startup_deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            ready.exists(),
            "The background child must start before cancellation is tested"
        );
        send.send(true).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(5), future)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err(), "Cancelled");
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(!marker.exists());
    }
}
