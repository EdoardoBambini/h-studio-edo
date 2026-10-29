use crate::{library, settings::Settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}
/// The pinned router reports loading/loaded/sleeping, but not its stop phase.
/// Only a matching lifecycle event for this instance can refine loaded to unloading.
pub fn catalog_model_state(state: &str, id: &str, logs: &[LogEntry]) -> String {
    if !matches!(state, "loaded" | "loading") {
        return state.to_owned();
    }
    for entry in logs.iter().rev() {
        let message = entry.message.as_str();
        let Some(name) = message
            .split_once("name=")
            .and_then(|(_, value)| value.split_whitespace().next())
        else {
            continue;
        };
        if name != id {
            continue;
        }
        if message.contains("spawning server instance") || message.contains("exited with status") {
            break;
        }
        if message.contains("stopping model instance")
            || message.contains("unloading model")
            || message.contains("removing LRU")
            || message.contains("evicting idle LRU")
        {
            return "unloading".into();
        }
    }
    state.to_owned()
}
pub struct Runner {
    pub child: Option<Child>,
    pub started: Option<Instant>,
    pub logs: Arc<Mutex<VecDeque<LogEntry>>>,
    pub last_error: Option<String>,
    pub endpoint: Option<String>,
}
impl Default for Runner {
    fn default() -> Self {
        Self {
            child: None,
            started: None,
            logs: Arc::new(Mutex::new(VecDeque::new())),
            last_error: None,
            endpoint: None,
        }
    }
}
impl Runner {
    pub fn push(&self, level: &str, message: String) {
        push_log(&self.logs, level, message);
    }
    pub fn running(&mut self) -> bool {
        if let Some(c) = self.child.as_mut() {
            match c.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) => {
                    self.last_error = Some(format!("Runner exited with {status}"));
                    self.push("error", format!("Runner exited with {status}"));
                }
                Err(e) => self.last_error = Some(e.to_string()),
            }
        }
        self.child = None;
        self.started = None;
        self.endpoint = None;
        false
    }
    pub fn start(
        &mut self,
        settings: &Settings,
        data_dir: &Path,
        resources: &Path,
    ) -> Result<(), String> {
        if self.running() {
            return Err("The managed runner is already running".into());
        }
        // The app never adopts another process that happens to use the API port.
        let listener=TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST,settings.api_port)).map_err(|_|format!("Port {} is occupied. Choose another API port; the existing process will not be stopped",settings.api_port))?;
        let binary = resolve_binary(settings, resources)?;
        let ini = library::generate_preset(settings)?;
        fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let preset = data_dir.join("models.ini");
        fs::write(&preset, ini).map_err(|e| e.to_string())?;
        let cache = data_dir.join("runtime-cache");
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let mut command = Command::new(&binary);
        command
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &settings.api_port.to_string(),
                "--models-preset",
            ])
            .arg(&preset)
            .args([
                "--models-max",
                "1",
                "--cors-origins",
                "localhost",
                "--models-autoload",
                "--no-skip-chat-parsing",
                "--metrics",
                "--slots",
                "--offline",
                "--no-mmproj",
                "--no-ui",
                "--log-colors",
                "off",
            ])
            .env("LLAMA_CACHE", &cache)
            .env("XDG_CACHE_HOME", &cache)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        if settings.amd_vulkan_workaround {
            command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000 | 0x00000200);
        }
        // Dynamic runtimes live beside the binary, never in a system directory.
        if let Some(bin_dir) = binary.parent() {
            #[cfg(target_os = "linux")]
            {
                let previous = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
                let mut paths = vec![bin_dir.to_path_buf(), bin_dir.join("lib")];
                paths.extend(std::env::split_paths(&previous));
                command.env(
                    "LD_LIBRARY_PATH",
                    std::env::join_paths(paths).map_err(|e| e.to_string())?,
                );
            }
            #[cfg(target_os = "macos")]
            {
                let previous = std::env::var_os("DYLD_LIBRARY_PATH").unwrap_or_default();
                let mut paths = vec![bin_dir.to_path_buf(), bin_dir.join("lib")];
                paths.extend(std::env::split_paths(&previous));
                command.env(
                    "DYLD_LIBRARY_PATH",
                    std::env::join_paths(paths).map_err(|e| e.to_string())?,
                );
            }
            #[cfg(windows)]
            {
                let previous = std::env::var_os("PATH").unwrap_or_default();
                let mut paths = vec![bin_dir.to_path_buf()];
                paths.extend(std::env::split_paths(&previous));
                command.env(
                    "PATH",
                    std::env::join_paths(paths).map_err(|e| e.to_string())?,
                );
            }
        }
        drop(listener);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot launch bundled llama.cpp: {e}"))?;
        let out = child.stdout.take();
        let err = child.stderr.take();
        if let Some(stream) = out {
            let logs = self.logs.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    push_log(&logs, "info", line);
                }
            });
        }
        if let Some(stream) = err {
            let logs = self.logs.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let level = if line.to_lowercase().contains("error") {
                        "error"
                    } else {
                        "info"
                    };
                    push_log(&logs, level, line);
                }
            });
        }
        self.push(
            "info",
            format!(
                "Started bundled llama.cpp (PID {}) on 127.0.0.1:{}",
                child.id(),
                settings.api_port
            ),
        );
        self.child = Some(child);
        self.started = Some(Instant::now());
        self.last_error = None;
        self.endpoint = Some(format!("http://127.0.0.1:{}", settings.api_port));
        Ok(())
    }
    pub fn stop(&mut self) -> Result<(), String> {
        #[cfg(windows)]
        use std::os::windows::process::CommandExt;
        let mut child = match self.child.take() {
            Some(c) => c,
            None => return Ok(()),
        };
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGTERM);
            }
            #[cfg(windows)]
            {
                let _ = Command::new("taskkill")
                    .args(["/PID", &child.id().to_string(), "/T"])
                    .creation_flags(0x08000000)
                    .status();
            }
            let start = Instant::now();
            loop {
                if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                    break;
                }
                if start.elapsed() > Duration::from_secs(5) {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        let _ = Command::new("taskkill")
                            .args(["/PID", &child.id().to_string(), "/T", "/F"])
                            .creation_flags(0x08000000)
                            .status();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.started = None;
        self.endpoint = None;
        self.push("info", "Managed runner stopped".into());
        Ok(())
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
fn push_log(logs: &Arc<Mutex<VecDeque<LogEntry>>>, level: &str, message: String) {
    if let Ok(mut logs) = logs.lock() {
        if logs.len() >= 1000 {
            logs.pop_front();
        }
        logs.push_back(LogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            level: level.into(),
            message: message.chars().take(8192).collect(),
        });
    }
}
pub(crate) fn resolve_binary(settings: &Settings, resources: &Path) -> Result<PathBuf, String> {
    if !settings.runner_path.is_empty() {
        let p = PathBuf::from(&settings.runner_path);
        if p.is_absolute() && p.is_file() {
            return Ok(p);
        }
        return Err("Advanced runner override must be an absolute executable path".into());
    }
    let name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let paths = [
        resources.join("runtimes").join(name),
        resources.join("runtimes/bin").join(name),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/runtimes")
            .join(name),
        resources.join(name),
    ];
    paths.into_iter().find(|p|p.is_file()).ok_or("The bundled llama.cpp runtime is missing. Development builds require `npm run runtime:prepare`; packaged releases include it".into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn managed_process_stops_without_adopting_an_occupied_port() {
        let root = std::env::temp_dir().join(format!("llama-deck-runner-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let binary = root.join("fake llama server");
        fs::write(&binary, "#!/bin/sh\nexec sleep 60\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        let model = root.join("test model.gguf");
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        fs::write(&model, header).unwrap();
        let reserved = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        let settings = Settings {
            api_port: port,
            runner_path: binary.to_string_lossy().to_string(),
            model_directories: vec![root.to_string_lossy().to_string()],
            exposed_model_paths: vec![model.to_string_lossy().to_string()],
            ..Settings::default()
        };
        let mut runner = Runner::default();
        assert!(runner
            .start(&settings, &root, &root)
            .unwrap_err()
            .contains("occupied"));
        assert!(runner.child.is_none());
        runner.stop().unwrap();
        assert!(reserved.local_addr().is_ok());
        drop(reserved);
        runner.start(&settings, &root, &root).unwrap();
        assert!(runner.running());
        let pid = runner.child.as_ref().unwrap().id();
        runner.stop().unwrap();
        assert!(!runner.running());
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    fn event(message: &str) -> LogEntry {
        LogEntry {
            timestamp: String::new(),
            level: "info".into(),
            message: message.into(),
        }
    }
    #[test]
    fn only_current_matching_router_stop_events_report_unloading() {
        let stop = event("stopping model instance name=coder");
        assert_eq!(
            catalog_model_state("loaded", "coder", std::slice::from_ref(&stop)),
            "unloading"
        );
        assert_eq!(
            catalog_model_state("sleeping", "coder", std::slice::from_ref(&stop)),
            "sleeping"
        );
        assert_eq!(
            catalog_model_state("loaded", "other", std::slice::from_ref(&stop)),
            "loaded"
        );
        assert_eq!(
            catalog_model_state("loaded", "coder2", std::slice::from_ref(&stop)),
            "loaded"
        );
        assert_eq!(
            catalog_model_state(
                "loaded",
                "coder",
                &[
                    stop,
                    event("spawning server instance with name=coder on port 9090")
                ]
            ),
            "loaded"
        );
        assert_eq!(
            catalog_model_state(
                "loading",
                "coder",
                &[event("waiting until model name=coder is fully loaded...")]
            ),
            "loading"
        );
    }
}
