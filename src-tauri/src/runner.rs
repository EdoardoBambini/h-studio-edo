use crate::{library, settings::Settings};
#[path = "runner_catalog.rs"]
pub(crate) mod catalog_updates;
#[path = "memory_budget.rs"]
mod memory_budget;
#[path = "runner_process.rs"]
mod process;
#[path = "runner_fit_plan.rs"]
pub(crate) mod fit_plan;
#[path = "runner_failure.rs"]
pub(crate) mod failure;
#[path = "runtime_selection.rs"]
pub(crate) mod runtime_selection;
#[path = "runtime_device_policy.rs"]
mod runtime_device_policy;
pub(crate) use memory_budget::available_memory as system_available_memory;
pub(crate) use memory_budget::{
    admission_ram_budget, attributed_process_memory, fit_vram_budget, validate_ram_reserve,
};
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
    if !matches!(state, "loaded" | "loading" | "sleeping") {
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
    pub runtime_path: Option<PathBuf>,
    process_guard: Option<process::ProcessGuard>,
    api_server: Option<crate::model_api::ApiServer>,
    backend_endpoint: Option<String>,
    auto_device: Option<String>,
    device_report: Option<runtime_selection::RuntimeDevices>,
    fit_memory_plan: Option<fit_plan::FitMemoryPlan>,
    runtime_started: Option<chrono::DateTime<chrono::Utc>>,
}
impl Default for Runner {
    fn default() -> Self {
        Self {
            child: None,
            started: None,
            logs: Arc::new(Mutex::new(VecDeque::new())),
            last_error: None,
            endpoint: None,
            runtime_path: None,
            process_guard: None,
            api_server: None,
            backend_endpoint: None,
            auto_device: None,
            device_report: None,
            fit_memory_plan: None,
            runtime_started: None,
        }
    }
}
impl Runner {
    /// Owner-only passive telemetry. The public endpoint deliberately hides
    /// private models and native process/path fields.
    pub(crate) fn telemetry_endpoint(&self) -> Option<String> { self.backend_endpoint.clone() }
    pub(crate) fn cached_device_report(&self) -> Option<runtime_selection::RuntimeDevices> {
        self.child.as_ref().and(self.device_report.clone())
    }
    fn auto_preset(&self, settings: &Settings, ini: String) -> Result<String, String> {
        let runtime_settings = library::runtime_settings(settings)?;
        let settings = &runtime_settings;
        let resolved = if let Some(report) = &self.device_report {
            runtime_selection::resolve_settings_devices(settings, report)?
        } else { settings.clone() };
        let needs_auto_draft_device = self.auto_device.is_some() && resolved.device.is_empty()
            && resolved.effective_profiles().iter().any(|profile| library::profile_uses_cpu_auto_context(profile, &resolved)
                && profile.device.as_deref().is_none_or(str::is_empty)
                && profile.active_draft().is_some_and(|draft| !draft.embedded && draft.device.as_deref().is_none_or(str::is_empty)));
        let mut ini = if resolved.device != settings.device || resolved.model_profiles != settings.model_profiles || needs_auto_draft_device {
            library::generate_preset_with_auto_device(&resolved,self.auto_device.as_deref())?
        } else { ini };
        if settings.device.is_empty() {
            if let Some(device) = &self.auto_device {
                ini = ini.replacen("[*]\n", &format!("[*]\ndevice = {device}\n"), 1);
            }
        }
        if let Some(plan) = &self.fit_memory_plan {
            ini = plan.apply(&resolved, self.auto_device.as_deref(), ini);
        }
        Ok(ini)
    }
    pub fn push(&self, level: &str, message: String) {
        push_log(&self.logs, level, message);
    }
    pub fn catalog_only(&self) -> bool {
        self.child.is_none() && self.api_server.is_some()
    }
    pub fn running(&mut self) -> bool {
        if self.catalog_only() {
            return true;
        }
        let lifecycle = self
            .process_guard
            .as_ref()
            .map(|guard| guard.lifecycle.clone());
        let _lifecycle = lifecycle.as_ref().and_then(|lock| lock.lock().ok());
        if self.child.is_some() {
            if let Some(guard) = &self.process_guard {
                match guard.cleanup_before_reap() {
                    Ok(false) => return true,
                    Ok(true) => {}
                    Err(error) => {
                        self.last_error = Some(error);
                        return true;
                    }
                }
            }
        }
        if let Some(c) = self.child.as_mut() {
            match c.try_wait() {
                Ok(None) => return true,
                Ok(Some(status)) => {
                    #[cfg(windows)]
                    if let Some(guard) = &self.process_guard {
                        if let Err(error) = guard.stop_tree() {
                            self.last_error = Some(error);
                            return true;
                        }
                    }
                    let reason = self.runtime_started.and_then(|since| {
                        let logs = self.logs.lock().ok()?;
                        failure::provider_explanation(&logs, since)
                    });
                    self.last_error = Some(match reason {
                        Some(reason) => format!("Provider exited with {status}. {reason}"),
                        None => format!("Provider exited with {status}"),
                    });
                    self.push("error", format!("Provider exited with {status}"));
                }
                Err(e) => self.last_error = Some(e.to_string()),
            }
        }
        self.child = None;
        self.runtime_started = None;
        self.api_server = None;
        self.process_guard.take();
        self.started = None;
        self.endpoint = None;
        self.backend_endpoint = None;
        false
    }
    pub fn clear_error(&mut self, expected: &str) -> Result<(), String> {
        self.running();
        if self.last_error.as_deref() != Some(expected) {
            return Err(
                "The provider error changed. Review the current message before dismissing it."
                    .into(),
            );
        }
        self.last_error = None;
        Ok(())
    }
    pub fn start(
        &mut self,
        settings: &Settings,
        data_dir: &Path,
        resources: &Path,
    ) -> Result<(), String> {
        if self.running() {
            return Err("The managed provider is already running".into());
        }
        self.start_with_api(settings, data_dir, resources, None, true)
    }
    pub fn reconfigure_empty(
        &mut self,
        settings: &Settings,
        data_dir: &Path,
        resources: &Path,
    ) -> Result<(), String> {
        if !self.catalog_only() {
            return Err("Stop the provider before changing runtime settings".into());
        }
        if self.last_error.is_some() {
            return Err("Restart the provider before changing runtime settings after a catalog recovery failure".into());
        }
        let preset = data_dir.join("models.ini");
        let saved_preset = fs::read(&preset).ok();
        let reused = (self.endpoint.as_deref()
            == Some(format!("http://127.0.0.1:{}", settings.api_port).as_str()))
        .then(|| self.api_server.clone())
        .flatten();
        let mut replacement = Self::default();
        replacement.logs = self.logs.clone();
        let has_models = !library::runtime_profiles(settings)?.is_empty();
        let result = replacement
            .start_with_api(settings, data_dir, resources, reused, !has_models)
            .and_then(|()| {
                if has_models {
                    replacement.wait_catalog_ready(settings)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = result {
            let cleanup = replacement.stop();
            catalog_updates::restore_preset(&preset, saved_preset.as_deref())?;
            return Err(match cleanup {
                Ok(()) => error,
                Err(cleanup) => {
                    format!("{error}. Could not finish stopping the failed runtime: {cleanup}")
                }
            });
        }
        if has_models {
            replacement
                .api_server
                .as_ref()
                .ok_or("Provider API is unavailable")?
                .configure_settings(
                    replacement
                        .backend_endpoint
                        .clone()
                        .ok_or("Provider backend is unavailable")?,
                    settings,
                )?;
        }
        std::mem::swap(self, &mut replacement);
        Ok(())
    }
    fn start_with_api(
        &mut self,
        settings: &Settings,
        data_dir: &Path,
        resources: &Path,
        reused: Option<crate::model_api::ApiServer>,
        publish: bool,
    ) -> Result<(), String> {
        let public_settings = settings;
        let runtime_settings = library::runtime_settings(settings)?;
        let settings = &runtime_settings;
        // Keep an empty provider's listener alive while its first runtime starts.
        let listener = if reused.is_none() {
            Some(crate::model_api::bind_owned_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST,settings.api_port).into()).map_err(|_|format!("Port {} is occupied. Choose another API port; the existing process will not be stopped",settings.api_port))?)
        } else {
            None
        };
        if !settings
            .effective_profiles()
            .iter()
            .any(|profile| profile.enabled)
        {
            let api = match reused {
                Some(api) => api,
                None => crate::model_api::ApiServer::start_empty(listener.unwrap())?,
            };
            api.configure_settings(String::new(), public_settings)?;
            self.api_server = Some(api);
            self.process_guard.take();
            self.started = Some(Instant::now());
            self.endpoint = Some(format!("http://127.0.0.1:{}", settings.api_port));
            self.runtime_path = None;
            self.device_report = None;
            self.fit_memory_plan = None;
            self.runtime_started = None;
            self.backend_endpoint = None;
            self.last_error = None;
            let message = if settings.image_profiles.iter().any(|profile| profile.enabled) {
                "Provider online"
            } else {
                "Provider online; no models available through the API"
            };
            self.push("info", message.into());
            return Ok(());
        }
        let prepared = if settings.runner_path.is_empty() {
            crate::acceleration::cached_resources(data_dir, resources)
        } else { None };
        let resources = prepared.as_deref().unwrap_or(resources);
        let selected = runtime_selection::select(resolve_binary(settings, resources)?, settings)?;
        self.auto_device = selected.report.as_ref().map(|report| report.recommended.device_ids.join(","))
            .map(|ids| if ids.is_empty() {"none".into()} else {ids});
        self.device_report = selected.report.clone();
        let runtime_devices = selected.report;
        runtime_selection::ensure_vulkan_policy(&selected.binary, settings, runtime_devices.as_ref())?;
        if let Some(warning) = selected.warning {
            self.push("warning", warning);
        }
        let binary = selected.binary;
        let backend_listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let backend_port = backend_listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        self.fit_memory_plan = Some(fit_plan::FitMemoryPlan::capture(self.device_report.as_ref()));
        let ini = self.auto_preset(settings, library::generate_preset(settings)?)?;
        fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let preset = data_dir.join("models.ini");
        catalog_updates::atomic_write(&preset, ini.as_bytes())?;
        let cache = data_dir.join("runtime-cache");
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let mut command = Command::new(&binary);
        command
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &backend_port.to_string(),
                "--models-preset",
            ])
            .arg(&preset)
            .args([
                "--models-max",
                &settings.max_loaded_models.to_string(),
                "--cors-origins",
                "localhost",
                "--models-autoload",
                "--no-skip-chat-parsing",
                "--metrics",
                "--slots",
                "--offline",
                "--no-ui",
                "--log-colors",
                "off",
            ])
            .env("LLAMA_CACHE", &cache)
            .env("XDG_CACHE_HOME", &cache)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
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
        if settings.runner_path.is_empty(){command.args(["--models-memory-margin","1024"]);}
        // Use the same isolated libraries during probing and actual inference.
        runtime_selection::configure_environment(&mut command, &binary, settings)?;
        runtime_device_policy::launch_tweaks(&mut command, settings, runtime_devices.as_ref());
        let backend = format!("http://127.0.0.1:{backend_port}");
        let api_server = match reused {
            Some(api) => api,
            // A new public listener stays fail-closed while header inspection
            // builds its public/private catalog. Publish routing only after
            // both catalogs and their authorization policy are complete.
            None => crate::model_api::ApiServer::start_empty(listener.unwrap())?,
        };
        if publish { api_server.configure_settings(backend.clone(), public_settings)?; }
        api_server.set_runtime_logs(self.logs.clone());
        api_server.set_load_policy(settings,runtime_devices.as_ref().map(|report|report.recommended.backend.as_str()).unwrap_or("cpu"));
        api_server.set_cold_fit(preset.clone(), self.device_report.clone(), self.auto_device.clone())?;
        self.runtime_started = Some(chrono::Utc::now());
        drop(backend_listener);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot launch bundled llama.cpp: {e}"))?;
        let guard = match process::ProcessGuard::start(&child, self.logs.clone())
        {
            Ok(guard) => guard,
            Err(error) => {
                let _ = process::stop_owned_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        self.process_guard = Some(guard);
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
        self.runtime_path = Some(binary);
        self.child = Some(child);
        self.api_server = Some(api_server);
        self.started = Some(Instant::now());
        self.last_error = None;
        self.endpoint = Some(format!("http://127.0.0.1:{}", settings.api_port));
        self.backend_endpoint = Some(backend.clone());
        if publish {
            self.api_server
                .as_ref()
                .unwrap()
                .configure_settings(backend, public_settings)?;
        }
        Ok(())
    }
    pub(crate) fn set_image_executor(&self, executor: crate::image_tasks::ImageExecutor) {
        if let Some(api) = &self.api_server {
            api.set_image_executor(executor);
        }
    }

    pub(crate) fn model_control(&mut self) -> Result<(crate::model_api::ApiServer, String), String> {
        if !self.running() {
            return Err("Start the provider before managing loaded models".into());
        }
        Ok((self.api_server.clone().ok_or("Provider API is unavailable")?, self.backend_endpoint.clone().unwrap_or_default()))
    }
    pub fn stop(&mut self) -> Result<(), String> {
        let lifecycle = self
            .process_guard
            .as_ref()
            .map(|guard| guard.lifecycle.clone());
        let _lifecycle = lifecycle.as_ref().and_then(|lock| lock.lock().ok());
        #[cfg(windows)]
        use std::os::windows::process::CommandExt;
        let mut child = match self.child.take() {
            Some(c) => c,
            None => {
                self.api_server = None;
                self.process_guard.take();
                self.started = None;
                self.endpoint = None;
                self.runtime_path = None;
                self.runtime_started = None;
                self.backend_endpoint = None;
                return Ok(());
            }
        };
        let process_guard = self.process_guard.take();
        // Signal before reaping; even an already-exited Unix root retains its
        // PID/group identity until the child is reaped below.
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGTERM);
        }
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &child.id().to_string(), "/T"])
                .creation_flags(0x08000000)
                // Console children commonly reject graceful taskkill. The
                // owned-job fallback below verifies their final termination.
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let start = Instant::now();
        loop {
            let ready = match &process_guard {
                Some(guard) => guard.cleanup_before_reap(),
                None => Ok(true),
            };
            let ready = match ready {
                Ok(ready) => ready,
                Err(error) => {
                    self.child = Some(child);
                    self.process_guard = process_guard;
                    return Err(error);
                }
            };
            if ready {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {}
                    Err(error) => {
                        self.child = Some(child);
                        self.process_guard = process_guard;
                        return Err(error.to_string());
                    }
                }
            }
            if start.elapsed() > Duration::from_secs(5) {
                let killed = match &process_guard {
                    Some(guard) => guard.stop_tree(),
                    None => process::stop_owned_tree(child.id()),
                };
                if let Err(error) = killed {
                    self.child = Some(child);
                    self.process_guard = process_guard;
                    return Err(error);
                }
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        #[cfg(windows)]
        if let Some(guard) = &process_guard {
            guard.stop_tree()?;
        }
        drop(process_guard);
        self.started = None;
        self.endpoint = None;
        self.api_server = None;
        self.backend_endpoint = None;
        self.runtime_started = None;
        self.push("info", "Managed provider stopped".into());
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
        return Err("Advanced provider override must be an absolute executable path".into());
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
    fn automatic_device_is_a_preset_default_and_never_a_cli_override() {
        let mut runner=Runner::default();runner.auto_device=Some("CUDA0".into());
        let mut settings=Settings::default();
        let ini="[*]\nctx-size = 4096\n[explicit]\ndevice = Vulkan0\n".to_owned();
        assert_eq!(runner.auto_preset(&settings,ini.clone()).unwrap(),"[*]\ndevice = CUDA0\nctx-size = 4096\n[explicit]\ndevice = Vulkan0\n");
        settings.device="none".into();assert_eq!(runner.auto_preset(&settings,ini.clone()).unwrap(),ini);
    }
    #[test]
    fn active_owners_reuse_hardware_results_without_starting_another_gpu_check() {
        let root=std::env::temp_dir().join(format!("hstudio-cached-devices-{}",uuid::Uuid::new_v4()));
        let state=crate::CoreState::new(root.join("data"),root.join("missing-resources")).unwrap();
        let report=runtime_device_policy::report(vec![runtime_selection::RuntimeDevice{id:"CUDA41".into(),name:"Owner's verified fixture".into(),verification:"verified".into(),..Default::default()}],None);
        {
            let mut runner=state.runner.lock().unwrap();
            runner.child=Some(Command::new("/bin/sh").args(["-c","exec sleep 20"]).spawn().unwrap());
            runner.device_report=Some(report);
        }
        let result=state.inference_devices();
        let mut runner=state.runner.lock().unwrap();
        let mut child=runner.child.take().unwrap();let _=child.kill();let _=child.wait();
        assert_eq!(result.unwrap().devices[0].id,"CUDA41");
        drop(runner);drop(state);fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn managed_process_stops_without_adopting_an_occupied_port() {
        let root = std::env::temp_dir().join(format!("h-studio-runner-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let binary = root.join("fake llama server");
        fs::write(&binary, "#!/bin/sh\nexec sleep 60\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        let model = root.join("test model.gguf");
        let header = crate::library::test_gguf_descriptor();
        fs::write(&model, header).unwrap();
        let reserved = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        let settings = Settings {
            api_port: port,
            runner_path: binary.to_string_lossy().to_string(),
            model_directories: vec![root.to_string_lossy().to_string()],
            model_profiles: vec![crate::settings::ModelProfile {
                id: "fixture".into(),
                api_alias: crate::library::model_id(&model),
                model_path: model.to_string_lossy().into_owned(),
                ..Default::default()
            }],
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
    #[test]
    fn dismissing_a_provider_error_checks_the_current_message() {
        let mut runner = Runner::default();
        runner.last_error = Some("Provider exited".into());
        assert!(runner.clear_error("Old error").is_err());
        assert_eq!(runner.last_error.as_deref(), Some("Provider exited"));
        runner.clear_error("Provider exited").unwrap();
        assert!(!runner.running());
        assert!(runner.last_error.is_none());
    }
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
            "unloading"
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
