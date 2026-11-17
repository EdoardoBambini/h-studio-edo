mod application_icon;
mod agent;
mod agent_commands;
mod agent_providers;
mod agent_attachments;
mod agent_images;
mod image_skill;
mod image_api;
mod image_generation;
mod image_tasks;
mod system_skills;
mod marketplaces;
mod marketplace_commands;
mod integration_icons;
pub mod api_keys;
mod boot_diagnostics;
mod chat_remote;
mod connection_setup;
mod downloads;
mod desktop_chrome;
mod desktop_menu;
mod desktop_context_menu;
mod integrations;
mod integration_install;
mod integration_schema;
mod integration_auth;
mod integration_catalog;
mod integration_skills;
mod skill_metadata;
mod integration_transport;
mod gguf;
mod gpu_memory;
mod cuda_compat;
mod acceleration;
mod acceleration_commands;
#[cfg(any(target_os = "linux", test))]
mod gpu_name;
mod library;
mod model_api;
mod model_configurations;
mod monitor;
mod native_security;
mod power_access;
mod provider_health;
mod provider_control;
mod provider_mutation;
pub mod remote;
mod runner;
mod scroll_pointer;
pub mod service;
pub mod settings;
mod template;
mod tray;
mod updates;
#[cfg(target_os = "macos")]
mod mac_install;

/// macOS completes the initial Finder/DMG install before any provider starts.
pub fn prepare_desktop_launch(arguments: &[String]) -> bool {
    #[cfg(target_os = "macos")]
    { mac_install::before_desktop_launch(arguments) }
    #[cfg(not(target_os = "macos"))]
    { let _ = arguments; true }
}

use downloads::{DownloadJob, Downloads};
use library::LocalModel;
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

#[derive(Clone)]
pub struct CoreState {
    pub settings: Arc<Mutex<settings::Settings>>,
    pub data_dir: PathBuf,
    pub resources: PathBuf,
    pub client: Client,
    runner: Arc<Mutex<runner::Runner>>,
    runner_configuration: Arc<Mutex<Option<RunnerObservation>>>,
    provider_health: Arc<Mutex<provider_health::HealthProbe>>,
    downloads: Arc<Downloads>,
    acceleration: acceleration::AccelerationManager,
    download_restore_error: Arc<Mutex<Option<String>>>,
    system: Arc<Mutex<monitor::Monitor>>,
    library: Arc<Mutex<Vec<LocalModel>>>,
    tray_available: Arc<std::sync::atomic::AtomicBool>,
    library_download_count: Arc<std::sync::atomic::AtomicUsize>,
    configuration_reconcile_pending: Arc<std::sync::atomic::AtomicBool>,
    metadata_catalog_refresh_pending: Arc<std::sync::atomic::AtomicBool>,
    operation_gate: Arc<Mutex<()>>,
    image_active: Arc<std::sync::atomic::AtomicBool>,
    image_jobs: Arc<image_tasks::ImageJobs>,
    #[cfg(test)]
    image_runtime_test_hash: Option<String>,
    scan_gate: Arc<Mutex<()>>,
    runner_transition: Arc<std::sync::atomic::AtomicU8>,
    gui_save_gate: Arc<tokio::sync::Mutex<()>>,
    gui_exit_state: Arc<std::sync::atomic::AtomicU8>,
    gui_launch_start_pending: Arc<std::sync::atomic::AtomicBool>,
    gui_runner_action: Arc<std::sync::atomic::AtomicU8>,
    gui_service_uncertain: Arc<std::sync::atomic::AtomicBool>,
}
/// A configuration transaction owns the process outside the state mutex. Reads
/// keep observing that same provider instead of waiting for probing or reload.
#[derive(Clone)]
struct RunnerObservation {
    running: bool,
    started: Option<Instant>,
    pid: Option<u32>,
    endpoint: Option<String>,
    telemetry_endpoint: Option<String>,
    error: Option<String>,
    runtime_path: Option<PathBuf>,
    mutation: Value,
    device_report: Option<runner::runtime_selection::RuntimeDevices>,
}
impl RunnerObservation {
    fn capture(runner: &mut runner::Runner) -> Self {
        let running = runner.running();
        Self {
            running,
            started: runner.started,
            pid: runner.child.as_ref().map(|child| child.id()),
            endpoint: runner.endpoint.clone(),
            telemetry_endpoint: runner.telemetry_endpoint(),
            error: runner.last_error.clone(),
            runtime_path: running.then(|| runner.runtime_path.clone()).flatten(),
            mutation: runner.mutation_state(),
            device_report: runner.cached_device_report(),
        }
    }
}
impl CoreState {
    pub fn new(data_dir: PathBuf, resources: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let settings_path = data_dir.join("settings.json");
        let mut settings = settings::load(&settings_path)?;
        #[cfg(test)]
        if !settings_path.exists() {
            // Native fixtures use fresh temporary stores. Model discovery at
            // Start must never traverse or load the developer's real library.
            settings.download_directory = data_dir.join("models").to_string_lossy().into_owned();
            settings.model_directories = vec![settings.download_directory.clone()];
        }
        apply_startup_policy(&mut settings);
        let default = settings::Settings::default().download_directory;
        if settings.download_directory == default {
            std::fs::create_dir_all(&default)
                .map_err(|e| format!("Cannot create the default model folder: {e}"))?;
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("hStudio/", env!("CARGO_PKG_VERSION")))
            .https_only(false)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("Too many redirects")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("Model downloads require HTTPS redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            settings: Arc::new(Mutex::new(settings)),
            data_dir,
            resources,
            client,
            runner: Arc::new(Mutex::new(runner::Runner::default())),
            runner_configuration: Arc::new(Mutex::new(None)),
            provider_health: Arc::new(Mutex::new(provider_health::HealthProbe::default())),
            downloads: Arc::new(Downloads::default()),
            acceleration: acceleration::AccelerationManager::default(),
            download_restore_error: Arc::new(Mutex::new(None)),
            system: Arc::new(Mutex::new(monitor::Monitor::new())),
            library: Arc::new(Mutex::new(vec![])),
            tray_available: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            library_download_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            configuration_reconcile_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            metadata_catalog_refresh_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            operation_gate: Arc::new(Mutex::new(())),
            image_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            image_jobs: Arc::new(image_tasks::ImageJobs::default()),
            #[cfg(test)]
            image_runtime_test_hash: None,
            scan_gate: Arc::new(Mutex::new(())),
            runner_transition: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_save_gate: Arc::new(tokio::sync::Mutex::new(())),
            gui_exit_state: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_launch_start_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            gui_runner_action: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_service_uncertain: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }
    pub(crate) fn inference_resources(&self) -> PathBuf {
        // An active router keeps its own executable and backend set until the
        // user restarts it. Device controls must describe that same runtime.
        if let Ok(observed) = self.observe_runner() {
            if let Some(binary) = observed.runtime_path {
                // Static Vulkan builds can select runtimes/cpu/llama-server.
                // Locate the owning manifest rather than assuming one level.
                for runtime in binary.ancestors().skip(1).take(3) {
                    if runtime.file_name().is_some_and(|name| name == "runtimes")
                        && runtime.join("runtime-manifest.json").is_file()
                    {
                        if let Some(root) = runtime.parent() {
                            return root.to_owned();
                        }
                    }
                }
                return self.resources.clone();
            }
        }
        acceleration::cached_resources(&self.data_dir, &self.resources)
            .unwrap_or_else(|| self.resources.clone())
    }
    pub(crate) fn clear_runner_error(&self, expected: &str) -> Result<(), String> {
        self.runner
            .lock()
            .map_err(|_| "Provider state unavailable")?
            .clear_error(expected)
    }
    pub fn settings_snapshot(&self) -> Result<settings::Settings, String> {
        Ok(self
            .settings
            .lock()
            .map_err(|_| "Settings state unavailable")?
            .clone())
    }
    fn adopt_settings(&self, saved: settings::Settings) -> Result<(), String> {
        let previous = self.settings_snapshot()?;
        *self
            .settings
            .lock()
            .map_err(|_| "Settings state unavailable")? = saved.clone();
        let mut library = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?;
        if previous.model_directories != saved.model_directories {
            library.clear();
        } else {
            model_configurations::annotate_library(&saved, &mut library);
        }
        Ok(())
    }
    pub fn endpoint(&self) -> Result<String, String> {
        let runner = self.observe_runner()?;
        if !runner.running {
            return Err("Start the hStudio provider first".into());
        }
        runner.endpoint.ok_or("Provider has no endpoint".into())
    }
    pub fn is_runner_running(&self) -> bool {
        self.observe_runner().is_ok_and(|runner| runner.running)
    }
    pub(crate) fn inference_devices(&self) -> Result<runner::runtime_selection::RuntimeDevices,String> {
        if let Some(report) = self.observe_runner()?.device_report { return Ok(report); }
        runner::runtime_selection::devices(&self.settings_snapshot()?, &self.inference_resources())
    }
    fn observe_runner(&self) -> Result<RunnerObservation, String> {
        let mut stored = self
            .runner
            .lock()
            .map_err(|_| "Provider state unavailable")?;
        let configuration = self
            .runner_configuration
            .lock()
            .map_err(|_| "Provider configuration unavailable")?;
        Ok(configuration
            .clone()
            .unwrap_or_else(|| RunnerObservation::capture(&mut stored)))
    }
    /// Caller holds operation_gate. Process ownership is restored on every
    /// normal error path; snapshots and tray reads never wait for the operation.
    fn configure_runner(
        &self,
        action: impl FnOnce(&mut runner::Runner) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut owned = {
            let mut stored = self
                .runner
                .lock()
                .map_err(|_| "Provider state unavailable")?;
            let mut configuration = self
                .runner_configuration
                .lock()
                .map_err(|_| "Provider configuration unavailable")?;
            let mut observation = RunnerObservation::capture(&mut stored);
            observation.mutation["catalogUpdating"] = json!(true);
            *configuration = Some(observation);
            let owned = std::mem::take(&mut *stored);
            stored.logs = owned.logs.clone();
            owned
        };
        let result = action(&mut owned);
        owned.set_image_executor(image_tasks::ImageExecutor::from_core(self));
        let mut stored = self
            .runner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *stored = owned;
        *self
            .runner_configuration
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        result
    }
    pub(crate) async fn runner_status(&self) -> tray::Status {
        use tray::{Phase, Status};
        let transition = self
            .runner_transition
            .load(std::sync::atomic::Ordering::Acquire);
        if transition != 0 {
            return Status {
                active: true,
                phase: if transition == 1 {
                    Phase::Starting
                } else {
                    Phase::Stopping
                },
            };
        }
        let (active, endpoint, telemetry_endpoint, error, started, configuring) = match self.observe_runner() {
            Ok(runner) => (runner.running, runner.endpoint, runner.telemetry_endpoint, runner.error.is_some(), runner.started, runner.mutation["catalogUpdating"] == true),
            Err(_) => {
                return Status {
                    active: false,
                    phase: Phase::Error,
                }
            }
        };
        let phase = if active {
            match endpoint {
                Some(endpoint) => match self
                    .client
                    .get(format!("{endpoint}/health"))
                    .timeout(Duration::from_secs(1))
                    .send()
                    .await
                {
                    Ok(response) if response.status().is_success() => {
                        if let Ok(mut probe) = self.provider_health.lock() {
                            probe.observe(started, Ok(response.status().as_u16()), configuring);
                        }
                        // The public gateway catalog intentionally omits native
                        // status records and private profiles. Tray state must
                        // observe the owner's native catalog, like Home does.
                        let loaded = if let Some(telemetry_endpoint) = telemetry_endpoint {
                            match self
                                .client
                                .get(format!("{telemetry_endpoint}/models"))
                                .timeout(Duration::from_secs(1))
                                .send()
                                .await
                            {
                                Ok(response) => {
                                    response.json::<serde_json::Value>().await.ok().is_some_and(
                                        |catalog| {
                                            catalog["data"].as_array().is_some_and(|models| {
                                                models.iter().any(|model| {
                                                    matches!(
                                                        model["status"]["value"].as_str(),
                                                        Some("loaded" | "running")
                                                    )
                                                })
                                            })
                                        },
                                    )
                                }
                                Err(_) => false,
                            }
                        } else { false };
                        if loaded || self.image_active.load(std::sync::atomic::Ordering::Acquire) {
                            Phase::Loaded
                        } else {
                            Phase::Ready
                        }
                    }
                    response => {
                        let response = response.map(|value| value.status().as_u16()).map_err(|error| error.to_string());
                        if self.provider_health.lock().map_or(true, |mut probe| probe.observe(started, response, configuring).is_some()) {
                            Phase::Error
                        } else { Phase::Starting }
                    },
                },
                None => Phase::Starting,
            }
        } else if error {
            Phase::Error
        } else {
            Phase::Stopped
        };
        Status { active, phase }
    }
    pub fn start_runner(&self) -> Result<(), String> {
        self.start_runner_checked(|_| Ok(()))
    }
    fn start_desktop_runner(&self) -> Result<(), String> {
        self.start_runner_checked(|settings| {
            if settings.runner_before_login || service::daemon_available(&self.data_dir) {
                return Err("The system provider owns inference. Stop it before switching to the desktop provider.".into());
            }
            Ok(())
        })
    }
    fn start_runner_checked(
        &self,
        check: impl Fn(&settings::Settings) -> Result<(), String>,
    ) -> Result<(), String> {
        check(&self.settings_snapshot()?)?;
        // Both desktop startup and the headless service must publish the same
        // durable model defaults before the first inference request can arrive.
        self.scan()?;
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Provider operation unavailable")?;
        let settings = self.settings_snapshot()?;
        // Check ownership after acquiring the operation lock: a queued desktop
        // start must not outlive a completed switch to the boot service.
        check(&settings)?;
        if self.image_active.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Wait for image generation to finish before starting the provider.".into());
        }
        // An empty catalogue is a healthy provider state; no engine is needed.
        settings.validate()?;
        let mut owned = {
            let mut stored = self
                .runner
                .lock()
                .map_err(|_| "Provider state unavailable")?;
            if stored.running() {
                return Err("The managed provider is already running".into());
            }
            let owned = std::mem::take(&mut *stored);
            stored.logs = owned.logs.clone();
            owned
        };
        self.runner_transition
            .store(1, std::sync::atomic::Ordering::Release);
        let result = owned.start(&settings, &self.data_dir, &self.resources);
        if result.is_ok() {
            owned.set_image_executor(image_tasks::ImageExecutor::from_core(self));
        }
        if let Err(error) = &result {
            owned.last_error = Some(error.clone());
            owned.push("error", error.clone());
        }
        *self
            .runner
            .lock()
            .map_err(|_| "Provider state unavailable")? = owned;
        self.runner_transition
            .store(0, std::sync::atomic::Ordering::Release);
        result
    }
    pub fn stop_runner(&self) -> Result<(), String> {
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Provider operation unavailable")?;
        let mut owned = {
            let mut stored = self
                .runner
                .lock()
                .map_err(|_| "Provider state unavailable")?;
            let owned = std::mem::take(&mut *stored);
            stored.logs = owned.logs.clone();
            owned
        };
        self.runner_transition
            .store(2, std::sync::atomic::Ordering::Release);
        self.image_jobs.cancel();
        // Keep the API runtime alive while image futures handle cancellation
        // and await their native child. Closing it first would only schedule
        // a kill-on-drop instead of confirming engine cleanup.
        let images = self.image_jobs.wait_idle();
        let stopped = owned.stop();
        let result = stopped.and(images);
        *self
            .runner
            .lock()
            .map_err(|_| "Provider state unavailable")? = owned;
        self.runner_transition
            .store(0, std::sync::atomic::Ordering::Release);
        result
    }
    pub fn log(&self, level: &str, message: String) {
        if let Ok(r) = self.runner.lock() {
            r.push(level, message);
        }
    }
    /// Pure core transaction, also used by the authenticated same-app daemon.
    /// Saves never traverse library roots or remove temporarily unavailable profiles.
    pub fn persist_settings(
        &self,
        next: settings::Settings,
    ) -> Result<settings::Settings, String> {
        self.persist_settings_with_intent(next, false, None)
    }
    pub(crate) fn persist_settings_with_intent(
        &self,
        mut next: settings::Settings,
        preserve_model_configurations: bool,
        configuration_id: Option<&str>,
    ) -> Result<settings::Settings, String> {
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        let previous = self.settings_snapshot()?;
        if let Some(id) = configuration_id {
            next = model_configurations::configuration_change(&previous, &next, id)?;
        } else if preserve_model_configurations {
            next.model_profiles = previous.model_profiles.clone();
            next.image_profiles = previous.image_profiles.clone();
        }
        model_configurations::preserve_defaults(&previous, &mut next);
        apply_startup_policy(&mut next);
        next.validate()?;
        let image_associations_changed = previous.image_profiles.iter().any(|old| {
            !next.image_profiles.iter().any(|profile| profile.id == old.id && profile.image_model_id == old.image_model_id && profile.api_alias == old.api_alias)
        });
        let _image_files = if image_associations_changed {
            // Serializes image identity/association changes with generation and
            // deletion, including a deletion from the GUI under daemon ownership.
            let files = image_tasks::lock_model_files(self, true)?;
            Some(files)
        } else {
            None
        };
        for profile in &next.image_profiles {
            if !previous.image_profiles.iter().any(|old| old.id == profile.id && old.image_model_id == profile.image_model_id) {
                downloads::images::library_resolve(&next, &profile.image_model_id)?;
            }
        }
        if provider_mutation::memory_settings_changed(&previous, &next) {
            runner::validate_ram_reserve(&next)?;
        }
        if !next.download_directory.is_empty()
            && !next.model_directories.contains(&next.download_directory)
        {
            next.model_directories.push(next.download_directory.clone());
        }
        self.apply_settings_locked(&previous, &next)?;
        Ok(next)
    }
    /// The caller serializes writes/start/stop with operation_gate. Runtime
    /// configuration is transactional; persistent-only edits do not touch it.
    fn apply_settings_locked(
        &self,
        previous: &settings::Settings,
        next: &settings::Settings,
    ) -> Result<(), String> {
        self.apply_settings_with_file_commit(previous, next, None)
    }
    /// Stage deletion after idle mappings are released, keeping admission
    /// closed through the file operation and any catalogue rollback.
    fn apply_settings_with_file_commit(
        &self,
        previous: &settings::Settings,
        next: &settings::Settings,
        commit_files: Option<Box<dyn FnOnce() -> Result<(), String> + '_>>,
    ) -> Result<(), String> {
        let observation = self.observe_runner()?;
        let process_changed = provider_mutation::runtime_process_settings_changed(previous, next);
        let catalog_changed = provider_mutation::catalog_settings_changed(previous, next);
        if process_changed && commit_files.is_some() {
            return Err("A file transaction cannot change provider process settings".into());
        }
        if observation.running && observation.pid.is_some() && process_changed {
            return Err("Stop the provider before changing its port or GPU runtime".into());
        }
        let reconfigure = observation.running && (process_changed || catalog_changed);
        let path = self.data_dir.join("settings.json");
        settings::save(&path, next)?;
        let result = if reconfigure {
            self.configure_runner(|runner| {
                if process_changed {
                    runner.reconfigure_empty(next, &self.data_dir, &self.resources)
                } else {
                    match commit_files {
                        Some(commit) => runner.reconfigure_settings_then(
                            previous,
                            next,
                            &self.data_dir,
                            &self.resources,
                            catalog_changed,
                            commit,
                        ),
                        None => runner.reconfigure_settings(
                            previous,
                            next,
                            &self.data_dir,
                            &self.resources,
                            catalog_changed,
                        ),
                    }
                }
            })
        } else {
            commit_files.map_or(Ok(()), |commit| commit())
        };
        if let Err(error) = result {
            let restore_settings = settings::save(&path, previous);
            return Err(format!(
                "{error}{}",
                restore_settings
                    .err()
                    .map(|e| format!(". Could not restore settings: {e}"))
                    .unwrap_or_default()
            ));
        }
        self.adopt_settings(next.clone())?;
        Ok(())
    }
    fn complete_service_removal(&self) -> Result<(), String> {
        let _operation = self.operation_gate.lock().map_err(|_| "Settings operation unavailable")?;
        let previous = self.settings_snapshot()?;
        // The stopped daemon may have saved settings after the GUI last read
        // them. Restore desktop choices saved before enabling boot startup.
        let mut saved = settings::load(&self.data_dir.join("settings.json"))?;
        saved.runner_before_login = false;
        if let Some(previous) = saved.boot_desktop_startup.take() {
            previous.restore(&mut saved);
        }
        // The exited service's committed file is authoritative. Do not merge
        // old GUI defaults back into it after the service deleted a model.
        self.apply_settings_locked(&previous, &saved)
    }
    pub fn scan(&self) -> Result<Vec<LocalModel>, String> {
        let _scan = self
            .scan_gate
            .lock()
            .map_err(|_| "Scan state unavailable")?;
        let scanned_settings = self.settings_snapshot()?;
        let result = library::scan(&scanned_settings);
        let images = downloads::images::library_installed(&scanned_settings);
        let pairings = match downloads::auxiliaries::saved_profile_source(&self.data_dir) {
            Ok(source) => source,
            Err(error) => { self.log("warning", error); Downloads::default() }
        };
        for warning in result.warnings {
            self.log("warning", warning);
        }
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        let mut current = self.settings_snapshot()?;
        if current.model_directories != scanned_settings.model_directories {
            return self.library.lock().map(|stored| stored.clone()).map_err(|_| "Library state unavailable".into());
        }
        let (mut next, warnings) = model_configurations::reconcile(&current, &result.models, &images, &pairings);
        let activity = self.observe_runner()?.mutation;
        let deferred = model_configurations::defer_busy_auxiliaries(&current, &mut next, &activity);
        self.configuration_reconcile_pending.store(deferred, std::sync::atomic::Ordering::Release);
        for warning in warnings { self.log("warning", warning); }
        if next != current {
            self.apply_settings_locked(&current, &next)?;
            current = next;
        }
        let mut models = result.models;
        model_configurations::annotate_library(&current, &mut models);
        let metadata_changed = {
            let previous = self.library.lock().map_err(|_| "Library state unavailable")?;
            library::catalog_metadata(&previous) != library::catalog_metadata(&models)
        };
        if metadata_changed || self.metadata_catalog_refresh_pending.load(std::sync::atomic::Ordering::Acquire) {
            // A scan may change derived capabilities without changing settings.
            // Publish only metadata, preserving active requests and load policy.
            let refresh = self.configure_runner(|runner| runner.refresh_model_metadata(&current));
            self.metadata_catalog_refresh_pending.store(refresh.is_err(), std::sync::atomic::Ordering::Release);
            if let Err(error) = refresh { self.log("warning", format!("Model metadata will be refreshed on the next scan: {error}")); }
        }
        *self.library.lock().map_err(|_| "Library state unavailable")? = models.clone();
        Ok(models)
    }
    /// Desktop deletion owns the download queue and serializes with registration.
    pub fn delete_model(
        &self,
        id: &str,
        expected_size: u64,
        expected_modified: Option<String>,
    ) -> Result<Value, String> {
        self.require_download_history()?;
        let _files = self.downloads.file_gate.blocking_lock();
        let downloads = self.model_deletion_downloads(id)?;
        let result = self.delete_model_files(id, expected_size, expected_modified)?;
        self.finish_model_deletion(result, &downloads)
    }
    fn require_download_history(&self) -> Result<(), String> {
        if self.downloads.is_ready() { Ok(()) } else {
            Err("Wait for download history to finish loading before deleting a model".into())
        }
    }
    /// Called while the desktop download gate is held, before paths disappear.
    fn model_deletion_downloads(
        &self,
        id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let path = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .iter()
            .find(|model| model.id == id)
            .map(|model| model.path.clone())
            .ok_or("The model is no longer in the library. Scan again")?;
        let path = Path::new(&path);
        let jobs = self.downloads.jobs.lock().map_err(|_| "Download state unavailable")?;
        let matches: Vec<_> = jobs.values().filter(|job| {
            Path::new(&job.destination) == path || Path::new(&job.destination).canonicalize().is_ok_and(|candidate| candidate == path)
        }).collect();
        if matches.iter().any(|job| ["queued", "downloading", "verifying"].contains(&job.status.as_str())) {
            return Err("Pause this model's download before deleting it".into());
        }
        let ids: std::collections::HashSet<_> = matches.iter().map(|job| job.id.clone()).collect();
        drop(jobs);
        if self
            .downloads
            .cancellations
            .lock()
            .map_err(|_| "Download state unavailable")?
            .keys()
            .any(|id| ids.contains(id))
        {
            return Err(
                "Wait for this model's download to finish pausing before deleting it".into(),
            );
        }
        Ok(ids)
    }
    /// Shared model/settings transaction. The headless owner never edits the
    /// GUI's download journal; its caller holds the appropriate lifecycle gate.
    fn delete_model_files(
        &self,
        id: &str,
        expected_size: u64,
        expected_modified: Option<String>,
    ) -> Result<Value, String> {
        let _scan = self
            .scan_gate
            .lock()
            .map_err(|_| "Scan state unavailable")?;
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        let previous = self.settings_snapshot()?;
        let model = self.library.lock().map_err(|_| "Library state unavailable")?
            .iter().find(|model| model.id == id).cloned()
            .ok_or("The model is no longer in the library. Scan again")?;
        if !previous.model_directories.contains(&model.source_directory) {
            return Err("This model folder is no longer in the library".into());
        }
        let files = library::StagedDeletion::validate(&model, expected_size, &expected_modified)?;
        let mut next = previous.clone();
        next.model_profiles.retain_mut(|profile| {
            // Removing an auxiliary must not erase the primary model's saved
            // identity/settings. A primary deletion removes all its variants.
            if provider_mutation::path_uses_files(&profile.model_path, &files) { return false; }
            let references = |path: &str| provider_mutation::path_uses_files(path, &files);
            if profile.projector_path.as_deref().is_some_and(references) {
                profile.projector_path = None;
                if profile.vision_mode != Some(settings::AuxiliaryMode::Auto) { profile.vision_mode = Some(settings::AuxiliaryMode::Off); }
            }
            if profile.draft.as_ref().is_some_and(|draft| !draft.embedded && references(&draft.model_path)) {
                profile.draft = None;
                if profile.acceleration_mode != Some(settings::AuxiliaryMode::Auto) { profile.acceleration_mode = Some(settings::AuxiliaryMode::Off); }
            }
            if profile.lora.as_ref().is_some_and(|lora| references(&lora.model_path)) { profile.lora = None; }
            true
        });
        next.validate()?;
        // Remove routes and release any idle model mappings before touching
        // files. Busy/loading dependencies reject the transaction beforehand.
        let mut staged = None;
        self.apply_settings_with_file_commit(
            &previous,
            &next,
            Some(Box::new(|| {
                staged = Some(library::StagedDeletion::prepare(
                    &model,
                    expected_size,
                    &expected_modified,
                )?);
                Ok(())
            })),
        )?;
        let warnings = staged.ok_or("Model deletion was not committed")?.finish();
        self.library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .retain(|model| model.id != id);
        for warning in &warnings {
            self.log("warning", warning.clone());
        }
        Ok(
            json!({"settings":next,"models":self.library.lock().map_err(|_| "Library state unavailable")?.clone(),"warnings":warnings}),
        )
    }
    fn delete_image_model_files(&self, id: &str) -> Result<settings::Settings, String> {
        let _scan = self.scan_gate.lock().map_err(|_| "Scan state unavailable")?;
        let _operation = self.operation_gate.lock().map_err(|_| "Settings operation unavailable")?;
        let _files = image_tasks::lock_model_files(self, true)?;
        let previous = self.settings_snapshot()?;
        let mut next = previous.clone();
        next.image_profiles.retain(|profile| profile.image_model_id != id);
        let mut staged = None;
        self.apply_settings_with_file_commit(&previous, &next, Some(Box::new(|| {
            staged = Some(downloads::images::StagedModelRemoval::prepare(&previous, id)?);
            Ok(())
        })))?;
        if let Err(error) = staged.ok_or("Image model deletion was not committed")?.finish() {
            self.log("warning", format!("The image model was removed, but some temporary files could not be cleaned up: {error}"));
        }
        Ok(next)
    }
    /// Apply the model owner's result and retire only matching GUI history.
    fn finish_model_deletion(
        &self,
        mut result: Value,
        downloads: &std::collections::HashSet<String>,
    ) -> Result<Value, String> {
        let saved = serde_json::from_value(result["settings"].clone())
            .map_err(|error| format!("Cannot read saved model settings: {error}"))?;
        let models = serde_json::from_value(result["models"].clone())
            .map_err(|error| format!("Cannot read updated model library: {error}"))?;
        self.adopt_settings(saved)?;
        *self.library.lock().map_err(|_| "Library state unavailable")? = models;
        self.downloads.jobs.lock().map_err(|_| "Download state unavailable")?.retain(|id, _| !downloads.contains(id));
        if let Err(error) = self.downloads.persist() {
            let warning = format!("Model deleted, but download history could not be updated: {error}");
            self.log("warning", warning.clone());
            if let Some(warnings) = result["warnings"].as_array_mut() { warnings.push(json!(warning)); }
        }
        Ok(result)
    }
    pub async fn snapshot(&self) -> Result<Value, String> {
        let settings = self.settings_snapshot()?;
        let observation = self.observe_runner()?;
        let RunnerObservation {
            running,
            started,
            pid,
            endpoint,
            telemetry_endpoint,
            error,
            runtime_path: active_runtime,
            mut mutation,
            ..
        } = observation;
        let logs = self
            .runner
            .lock()
            .map_err(|_| "Provider state unavailable")?
            .logs
            .lock()
            .map(|logs| logs.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let endpoint =
            endpoint.unwrap_or_else(|| format!("http://127.0.0.1:{}", settings.api_port));
        let mut health = false;
        let mut latency = None;
        let mut models = vec![];
        let load_telemetry=self.runner.lock().ok().and_then(|mut runner|runner.model_control().ok()).map(|(api,_)|api);
        let mut slots = vec![];
        let mut version = Value::Null;
        let mut metrics = json!({"generationTokensPerSecond":null,"promptTokensPerSecond":null,"requestsProcessing":null,"requestsDeferred":null,"totalGeneratedTokens":null,"source":null});
        let mut error = error;
        if running {
            let before = Instant::now();
            match self
                .client
                .get(format!("{endpoint}/health"))
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(r) => {
                    health = r.status().is_success();
                    latency = Some(before.elapsed().as_millis() as u64);
                    let probe_error = self.provider_health.lock().map_err(|_| "Provider health state unavailable")?
                        .observe(started, Ok(r.status().as_u16()), self.runner_transition.load(std::sync::atomic::Ordering::Acquire) != 0 || mutation["catalogUpdating"] == true);
                    if error.is_none() { error = probe_error; }
                }
                Err(e) => {
                    let probe_error = self.provider_health.lock().map_err(|_| "Provider health state unavailable")?
                        .observe(started, Err(e.to_string()), self.runner_transition.load(std::sync::atomic::Ordering::Acquire) != 0 || mutation["catalogUpdating"] == true);
                    if error.is_none() { error = probe_error; }
                }
            }
            if let Some(telemetry_endpoint) = telemetry_endpoint.as_deref().filter(|_| health) {
                match self
                    .client
                    .get(format!("{telemetry_endpoint}/models"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => {
                        if let Ok(m) = r.json::<Value>().await {
                            if let Some(data) = m["data"].as_array() {
                                for m in data {
                                    let id = m["id"].as_str().unwrap_or("unknown");
                                    let state = runner::catalog_model_state(
                                        m["status"]["value"].as_str().unwrap_or("unknown"),
                                        id,
                                        &logs,
                                    );
                                    let profiles = settings.effective_profiles();
                                    let profile = profiles.iter().find(|p| p.api_alias == id);
                                    models.push(json!({"id":id,"name":profile.map(|p|p.name.as_str()).filter(|n|!n.is_empty()).unwrap_or(id),"path":m["path"],"state":state,"contextSize":m["meta"]["n_ctx"].as_u64().filter(|value| *value > 0).or_else(|| { let path = profile.map(|p| p.model_path.as_str())?; let context = self.library.lock().ok()?.iter().find(|model| model.path == path).and_then(|model| model.context_length); profile.and_then(|p| library::profile_context_size(p, settings.context_size, context)).map(u64::from) }),"sizeBytes":m["meta"]["size"]}));
                                    if let Some(progress)=load_telemetry.as_ref().and_then(|api|api.loading_progress(id,&state)) {
                                        let row=models.last_mut().unwrap();row["loadProgress"]=progress["loadProgress"].clone();row["loadStage"]=progress["loadStage"].clone();
                                    }
                                }
                            }
                        }
                    }
                    _ if mutation["catalogUpdating"] != true => {
                        error = Some("Bundled provider did not return its model catalog".into());
                    }
                    _ => {}
                }
                let mut model_metric_samples = Vec::new();
                for m in &mut models {
                    if m["state"] != "loaded" && m["state"] != "sleeping" {
                        continue;
                    }
                    let model_id = m["id"].as_str().unwrap_or_default().to_string();
                    let id = model_id.as_str();
                    let mut sleeping = m["state"] == "sleeping";
                    let mut model_metric_text = String::new();
                    let (metric_response, props_response) = tokio::join!(
                        self.client
                            .get(format!("{telemetry_endpoint}/metrics"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send(),
                        self.client
                            .get(format!("{telemetry_endpoint}/props"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send()
                    );
                    if let Ok(r) = metric_response {
                        if r.status().is_success() {
                            if let Ok(text) = r.text().await {
                                model_metric_text = text;
                            }
                        }
                    }
                    let model_metrics = parse_metrics(&model_metric_text);
                    model_metric_samples.push(model_metric_text);
                    if let Ok(r) = props_response {
                        if r.status().is_success() {
                            if let Ok(v) = r.json::<Value>().await {
                                sleeping = v["is_sleeping"].as_bool().unwrap_or(sleeping);
                                version = v["build_info"].clone();
                                if let Some(actual) = v["default_generation_settings"]["n_ctx"]
                                    .as_u64()
                                    .filter(|value| *value > 0)
                                {
                                    m["contextSize"] = json!(actual);
                                }
                            }
                        }
                    }
                    // /slots is an inference task in the pinned runtime and resets
                    // its idle timer. Only sample it while work is actually active;
                    // passive dashboard polling must allow the model to sleep.
                    if !sleeping
                        && (model_metrics["requestsProcessing"].as_f64().unwrap_or(0.0) > 0.0
                            || model_metrics["requestsDeferred"].as_f64().unwrap_or(0.0) > 0.0)
                    {
                        let slot_response = self
                            .client
                            .get(format!("{telemetry_endpoint}/slots"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send()
                            .await;
                        if let Ok(r) = slot_response {
                            if r.status().is_success() {
                                if let Ok(v) = r.json::<Value>().await {
                                    if let Some(items) = v.as_array() {
                                        for s in items {
                                            slots.push(json!({"id":s["id"].as_u64().unwrap_or(0),"modelId":id,"state":if s["is_processing"].as_bool().unwrap_or(false){"processing"}else{"idle"},"promptTokens":s["n_prompt_tokens"].as_u64().or(s["params"]["n_prompt_tokens"].as_u64()),"generatedTokens":s["next_token"]["n_decoded"].as_u64(),"tokensPerSecond":s["timings"]["predicted_per_second"].as_f64()}));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                metrics = aggregate_model_metrics(&model_metric_samples);
            }
        }
        let system_state = self.system.clone();
        let resources = self.resources.clone();
        let runtime_data = self.data_dir.clone();
        let runtime_settings = settings.clone();
        let (system, runtime_path) = tauri::async_runtime::spawn_blocking(move || {
            let mut sys = system_state
                .lock()
                .map_err(|_| "System telemetry unavailable")?;
            let system = monitor::sample(&mut sys, pid);
            drop(sys);
            let path = active_runtime
                .or_else(|| {
                    let prepared = if runtime_settings.runner_path.is_empty() {
                        acceleration::cached_resources(&runtime_data, &resources)
                    } else {
                        None
                    };
                    runner::resolve_binary(
                        &runtime_settings,
                        prepared.as_deref().unwrap_or(&resources),
                    )
                    .ok()
                })
                .map(|p| p.to_string_lossy().to_string());
            Ok::<_, String>((system, path))
        })
        .await
        .map_err(|e| e.to_string())??;
        let gpu = system["gpus"].as_array().and_then(|gpus| gpus.iter().max_by_key(|gpu| {
            (gpu["memoryKind"] == "dedicated", gpu["memoryTotalBytes"].as_u64().unwrap_or(0))
        })).map(|gpu| json!({
            "id":gpu["id"], "name":gpu["name"], "memoryKind":gpu["memoryKind"],
            "usagePercent":gpu["utilizationPercent"], "memoryUsedBytes":gpu["memoryUsedBytes"],
            "hstudioUsagePercent":gpu["hstudioUsagePercent"], "hstudioMemoryBytes":gpu["hstudioMemoryBytes"],
            "hstudioMemoryAccounting":gpu["hstudioMemoryAccounting"],
            "memoryTotalBytes":gpu["memoryTotalBytes"], "memoryAvailableBytes":gpu["memoryAvailableBytes"],
            "temperatureC":gpu["temperatureCelsius"], "powerWatts":gpu["powerWatts"], "powerAccess":gpu_memory::power_access_state(),
            "allocationBudgetBytes":gpu["allocationBudgetBytes"], "maxAllocationBytes":gpu["maxAllocationBytes"]
        }));
        let (downloads, library) = self.file_snapshot()?;
        // Admission counts cover streaming and queued requests; model states
        // additionally cover idle eviction and child cleanup after disconnect.
        let mut transitioning_aliases = models
            .iter()
            .filter(|model| matches!(model["state"].as_str(), Some("loading" | "unloading")))
            .filter_map(|model| model["id"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        transitioning_aliases.sort();
        mutation["transitioningAliases"] = json!(transitioning_aliases);
        let mut busy_aliases = mutation["busyAliases"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for slot in slots.iter().filter(|slot| slot["state"] == "processing") {
            if !busy_aliases.contains(&slot["modelId"]) {
                busy_aliases.push(slot["modelId"].clone());
            }
        }
        if metrics["requestsProcessing"].as_f64().unwrap_or(0.0) > 0.0
            || metrics["requestsDeferred"].as_f64().unwrap_or(0.0) > 0.0
        {
            for model in models
                .iter()
                .filter(|model| matches!(model["state"].as_str(), Some("loaded" | "sleeping")))
            {
                if !busy_aliases.contains(&model["id"]) {
                    busy_aliases.push(model["id"].clone());
                }
            }
        }
        mutation["busyAliases"] = json!(busy_aliases);
        if running && !health {
            mutation["unknownActivity"] = json!(true);
        }
        let image_settings = settings.clone();
        let image_models = tauri::async_runtime::spawn_blocking(move || downloads::images::library_installed(&image_settings))
            .await.map_err(|error| error.to_string())?;
        let image_backends = image_generation::available_backends(&self.resources);
        let image_runtime_ready = !image_backends.is_empty();
        let image_gpu_count = system["gpus"].as_array().map(Vec::len);
        Ok(
            json!({"timestamp":chrono::Utc::now().to_rfc3339(),"runner":{"mutation":mutation,"active":running || self.runner_transition.load(std::sync::atomic::Ordering::Acquire) != 0,"state":match self.runner_transition.load(std::sync::atomic::Ordering::Acquire){1=>"starting",2=>"stopping",_=>if health{"ready"}else if error.is_some(){"error"}else if running{"starting"}else{"stopped"}},"endpoint":format!("{endpoint}/v1"),"version":version.as_str(),"pid":pid,"latencyMs":latency,"error":error,"runtimePath":runtime_path,"imageJob":self.image_jobs.snapshot()},"system":{"hostname":system["hostname"].as_str().unwrap_or("This computer"),"os":system["os"].as_str().unwrap_or(std::env::consts::OS),"cpuName":system["cpuName"],"cpuPercent":system["cpuPercent"],"hstudioCpuPercent":system["hstudioCpuPercent"],"hstudioMemoryBytes":system["hstudioMemoryBytes"],"hstudioMemoryAccounting":system["hstudioMemoryAccounting"],"memoryUsedBytes":system["memoryUsedBytes"],"memoryTotalBytes":system["memoryTotalBytes"],"memoryTopology":system["memoryTopology"],"gpu":gpu},"models":models,"imageModels":image_models,"imageRuntimeReady":image_runtime_ready,"imageBackends":image_backends,"imageGpuCount":image_gpu_count,"slots":slots,"metrics":metrics,"downloads":downloads,"downloadQueueReady":self.downloads.is_ready(),"downloadQueueError":self.download_restore_error.lock().ok().and_then(|error| error.clone()),"library":library,"logs":logs}),
        )
    }
    fn file_snapshot(&self) -> Result<(Vec<DownloadJob>, Vec<LocalModel>), String> {
        let downloads = self
            .downloads
            .jobs
            .lock()
            .map_err(|_| "Download state unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let completed = downloads.iter().filter(|j| j.status == "completed").count();
        let retry_configuration = self.configuration_reconcile_pending.load(std::sync::atomic::Ordering::Acquire)
            && self.observe_runner().is_ok_and(|runner| {
                runner.mutation["unknownActivity"] != true && runner.mutation["catalogUpdating"] != true
                    && ["busyAliases", "transitioningAliases"].iter().all(|key| runner.mutation[*key].as_array().is_none_or(Vec::is_empty))
            });
        if self
            .library_download_count
            .swap(completed, std::sync::atomic::Ordering::Relaxed)
            != completed || retry_configuration
        {
            let state = self.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = scan_current_owner(state.clone()).await {
                    state.library_download_count.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
                    state.log("warning", error);
                }
            });
        }
        let library = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .clone();
        Ok((downloads, library))
    }
    fn merge_desktop_files(&self, snapshot: &mut Value) -> Result<(), String> {
        // Downloads belong to the visible app, so stopping inference cannot
        // cancel a model download or discard its progress/history.
        let (downloads, library) = self.file_snapshot()?;
        snapshot["downloads"] = json!(downloads);
        snapshot["downloadQueueReady"] = json!(self.downloads.is_ready());
        snapshot["downloadQueueError"] = json!(self
            .download_restore_error
            .lock()
            .ok()
            .and_then(|error| error.clone()));
        snapshot["library"] = json!(library);
        let runner = self
            .runner
            .lock()
            .map_err(|_| "Provider state unavailable")?;
        let local_logs = runner
            .logs
            .lock()
            .map_err(|_| "Provider logs unavailable")?;
        if let Some(logs) = snapshot["logs"].as_array_mut() {
            logs.extend(local_logs.iter().map(|entry| json!(entry)));
            logs.sort_by(|left, right| {
                left["timestamp"].as_str().cmp(&right["timestamp"].as_str())
            });
            if logs.len() > 1000 {
                logs.drain(..logs.len() - 1000);
            }
        }
        Ok(())
    }
}
fn apply_startup_policy(settings: &mut settings::Settings) {
    if settings.runner_before_login {
        settings.app_autostart = true;
        settings.start_minimized = true;
        settings.runner_autostart = true;
        settings.close_to_tray = true;
    } else {
        settings.start_minimized &= settings.app_autostart;
    }
}

/// The visible app owns downloads, while inference may belong to the boot
/// service. Model discovery/configuration writes always go to that owner.
async fn scan_current_owner(state: CoreState) -> Result<Vec<LocalModel>, String> {
    if let Some(result) = service::forward::<Vec<LocalModel>>(&state.data_dir, "scan_models", json!({})).await {
        let models = result?;
        if let Some(saved) = service::forward::<Value>(&state.data_dir, "get_settings", json!({})).await {
            state.adopt_settings(service::settings_for_write(saved?)?)?;
        }
        *state.library.lock().map_err(|_| "Library state unavailable")? = models.clone();
        return Ok(models);
    }
    tauri::async_runtime::spawn_blocking(move || state.scan()).await.map_err(|error| error.to_string())?
}

async fn stop_owned_runner(state: CoreState) -> Result<(), String> {
    let was_service = service::daemon_available(&state.data_dir);
    service::stop(state.clone()).await?;
    if was_service && !service::daemon_available(&state.data_dir) {
        // The runner service has gone away. The visible desktop now owns the
        // stopped state and must retain its saved profiles and model library.
        let owner = state.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut saved = settings::load(&owner.data_dir.join("settings.json"))?;
            apply_startup_policy(&mut saved);
            owner.adopt_settings(saved)?;
            let _ = owner.scan()?;
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    Ok(())
}

fn request_app_quit(app: tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    let state = app.state::<CoreState>().inner().clone();
    state
        .gui_launch_start_pending
        .store(false, Ordering::Release);
    if state
        .gui_exit_state
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let active = state.downloads.active_count().unwrap_or(0);
    let acceleration_active = state.acceleration.is_active();
    if active > 0 || acceleration_active {
        let message = if acceleration_active && active > 0 {
            "Downloads and GPU component setup are still in progress. Pause downloads, cancel GPU setup and quit? You can resume downloads from Models and start GPU setup again in Settings.".into()
        } else if acceleration_active {
            "GPU components are still being prepared. Cancel setup and quit? You can start setup again in Settings.".into()
        } else if active == 1 {
            "A download is still in progress. Pause it and quit? You can resume it from Models after reopening hStudio.".into()
        } else {
            format!("{active} downloads are still in progress. Pause them and quit? You can resume them from Models after reopening hStudio.")
        };
        let callback_app = app.clone();
        app.dialog()
            .message(message)
            .title(if acceleration_active {
                "Quit hStudio?"
            } else {
                "Pause downloads and quit?"
            })
            .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(
                if acceleration_active {
                    "Quit".into()
                } else {
                    "Pause and quit".into()
                },
                "Cancel".into(),
            ))
            .show(move |confirmed| {
                if confirmed {
                    finish_app_quit(callback_app, state);
                } else {
                    state.gui_exit_state.store(0, Ordering::Release);
                }
            });
    } else {
        finish_app_quit(app, state);
    }
}

fn finish_app_quit(app: tauri::AppHandle, state: CoreState) {
    agent_commands::cancel_all(&app);
    use std::sync::atomic::Ordering;
    tauri::async_runtime::spawn(async move {
        let _operation = state.gui_save_gate.lock().await;
        let result = async {
            agent_commands::prepare_close(&app).await?;
            state.downloads.prepare_close().await?;
            state.acceleration.prepare_close().await?;
            if state.settings_snapshot()?.runner_before_login {
                // Preserve the registered boot owner, as before; inference is
                // stopped and its next explicit Start uses that same owner.
                stop_owned_runner(state.clone()).await?;
            } else {
                // Ordinary Stop keeps hChat alive. Explicit Quit must still
                // drain/release the headless owner instead of leaking it.
                service::shutdown_owner(state.clone()).await?;
            }
            if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
                remote.shutdown().await;
            }
            Ok::<_, String>(())
        }
        .await;
        match result {
            Ok(()) => {
                state.gui_exit_state.store(2, Ordering::Release);
                app.exit(0);
            }
            Err(error) => {
                agent_commands::cancel_close(&app);
                state.downloads.cancel_close();
                state.gui_exit_state.store(0, Ordering::Release);
                state.log("error", format!("Could not quit: {error}"));
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
                app.dialog()
                    .message(format!(
                        "Background work could not be stopped or saved. hStudio will stay open.\n\n{error}"
                    ))
                    .title("Could not quit hStudio")
                    .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                    .show(|_| {});
            }
        }
    });
}

fn login_startup_change(
    old: &settings::Settings,
    new: &settings::Settings,
    development: bool,
) -> Result<Option<bool>, String> {
    if old.app_autostart == new.app_autostart {
        return Ok(None);
    }
    if development {
        return Err("Login startup requires a stable native build; the development UI needs its Vite server. Build with `tauri build --no-bundle` and change login startup from that build".into());
    }
    Ok(Some(new.app_autostart))
}
fn metric_values(text: &str) -> std::collections::HashMap<&str, f64> {
    let mut values = std::collections::HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split_whitespace();
        if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            if !k.contains('{') {
                if let Ok(n) = v.parse::<f64>() {
                    if n.is_finite() {
                        values.insert(k, n);
                    }
                }
            }
        }
    }
    values
}
fn parse_metrics(text: &str) -> Value {
    let values = metric_values(text);
    json!({"generationTokensPerSecond":values.get("llamacpp:predicted_tokens_seconds"),"promptTokensPerSecond":values.get("llamacpp:prompt_tokens_seconds"),"requestsProcessing":values.get("llamacpp:requests_processing"),"requestsDeferred":values.get("llamacpp:requests_deferred"),"totalGeneratedTokens":values.get("llamacpp:tokens_predicted_total"),"source":if values.is_empty(){None}else{Some("llama.cpp /metrics; cumulative averages")}})
}
fn aggregate_model_metrics(samples: &[String]) -> Value {
    if samples.len() <= 1 { return parse_metrics(samples.first().map(String::as_str).unwrap_or("")); }
    let values: Vec<_> = samples.iter().map(|text| metric_values(text)).collect();
    let sum = |key: &str| -> Option<f64> {
        values.iter().try_fold(0.0, |total, sample| {
            let value = *sample.get(key)?;
            let next = total + value;
            (value >= 0.0 && next.is_finite()).then_some(next)
        })
    };
    // Combine counters and elapsed compute time, rather than overwriting the
    // previous child or adding unrelated cumulative per-model average rates.
    let rate = |tokens, seconds| sum(tokens).zip(sum(seconds))
        .filter(|(_, elapsed)| *elapsed > 0.0)
        .map(|(tokens, elapsed)| tokens / elapsed)
        .filter(|value| value.is_finite());
    json!({"generationTokensPerSecond":rate("llamacpp:tokens_predicted_total","llamacpp:tokens_predicted_seconds_total"),
        "promptTokensPerSecond":rate("llamacpp:prompt_tokens_total","llamacpp:prompt_seconds_total"),
        "requestsProcessing":sum("llamacpp:requests_processing"),"requestsDeferred":sum("llamacpp:requests_deferred"),
        "totalGeneratedTokens":sum("llamacpp:tokens_predicted_total"),
        "source":if values.iter().any(|sample|!sample.is_empty()){Some("llama.cpp /metrics; combined cumulative averages")}else{None}})
}

#[tauri::command]
async fn get_settings(state: State<'_, CoreState>) -> Result<settings::Settings, String> {
    if let Some(result) = service::forward::<Value>(&state.data_dir, "get_settings", json!({})).await {
        let mut saved = service::settings_for_write(result?)?;
        apply_startup_policy(&mut saved);
        state.adopt_settings(saved.clone())?;
        return Ok(saved);
    }
    state.settings_snapshot()
}
#[tauri::command]
async fn save_settings(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    mut settings: settings::Settings,
    preserve_model_configurations: Option<bool>,
    configuration_id: Option<String>,
) -> Result<settings::Settings, String> {
    let state = state.inner().clone();
    let _save = state.gui_save_gate.lock().await;
    let previous = match service::forward::<Value>(&state.data_dir, "get_settings", json!({})).await
    {
        // Verify the service's write schema before changing OS login startup.
        Some(result) => service::settings_for_write(result?)?,
        None => state.settings_snapshot()?,
    };
    if let Some(id) = configuration_id.as_deref() {
        settings = model_configurations::configuration_change(&previous, &settings, id)?;
    }
    // Boot startup is applied by its own immediate OS transaction, never by
    // saving an unrelated draft captured before that transaction completed.
    settings.runner_before_login = previous.runner_before_login;
    settings.boot_desktop_startup = previous.boot_desktop_startup.clone();
    // Chat sharing is an immediate action. An older unsaved settings draft
    // cannot silently enable it again or disconnect already paired devices.
    settings.remote_chat = previous.remote_chat.clone();
    apply_startup_policy(&mut settings);
    let startup_change = login_startup_change(&previous, &settings, cfg!(debug_assertions))?;
    if let Some(enable) = startup_change {
        let app_update = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if enable {
                app_update.autolaunch().enable()
            } else {
                app_update.autolaunch().disable()
            }
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Could not update login startup: {e}"))?;
    }
    let mut local = true;
    let result = if let Some(result) = service::forward(
        &state.data_dir,
        "save_settings",
        json!({"settings":settings,"preserveModelConfigurations":preserve_model_configurations.unwrap_or(false),"configurationId":configuration_id}),
    )
    .await
    {
        local = false;
        result
    } else {
        let owned = state.clone();
        tauri::async_runtime::spawn_blocking(move || owned.persist_settings_with_intent(settings, preserve_model_configurations.unwrap_or(false), configuration_id.as_deref()))
            .await
            .map_err(|e| e.to_string())?
    };
    if result.is_err() && startup_change.is_some() {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = if previous.app_autostart {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            };
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if let Ok(saved) = &result {
        // A service owns persistence, but local window/startup behavior still
        // reads this desktop cache. Reconcile it without a second disk write.
        state.adopt_settings(saved.clone())?;
    }
    if local && result.is_ok() {
        if let Err(error) = remote::sync(&state).await {
            state.log("error", error);
        }
    }
    if result.is_ok() {
        if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
            if let Err(error) = remote.reconcile().await {
                state.log("error", error);
            }
        }
    }
    result
}
#[tauri::command]
async fn get_snapshot(state: State<'_, CoreState>) -> Result<Value, String> {
    desktop_snapshot(&state).await
}

async fn desktop_snapshot(state: &CoreState) -> Result<Value, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_snapshot", json!({})).await {
        let mut snapshot: Value = result?;
        snapshot["runner"]["ownerConnected"] = json!(true);
        state.merge_desktop_files(&mut snapshot)?;
        return Ok(snapshot);
    }
    let mut snapshot = state.snapshot().await?;
    // An ordinary desktop app is itself the owner; it needs no IPC connection.
    // A missing expected boot owner must still keep ownership-sensitive edits blocked.
    snapshot["runner"]["ownerConnected"] = json!(
        !state.settings_snapshot()?.runner_before_login
            && !state.gui_service_uncertain.load(std::sync::atomic::Ordering::Acquire)
    );
    Ok(snapshot)
}
#[tauri::command]
async fn runtime_devices(state: State<'_, CoreState>) -> Result<runner::runtime_selection::RuntimeDevices, String> {
    if let Some(result) = service::forward::<runner::runtime_selection::RuntimeDevices>(&state.data_dir, "runtime_devices", json!({})).await {
        return result;
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.inference_devices())
        .await.map_err(|error| error.to_string())?
}
#[tauri::command]
async fn scan_models(state: State<'_, CoreState>) -> Result<Vec<LocalModel>, String> {
    scan_current_owner(state.inner().clone()).await
}
#[tauri::command]
async fn delete_model(
    state: State<'_, CoreState>,
    id: String,
    expected_size_bytes: u64,
    expected_modified_at: Option<String>,
) -> Result<Value, String> {
    let _action = RunnerAction::begin(&state, false)?;
    let _settings = state.gui_save_gate.lock().await;
    delete_model_request(state.inner(), id, expected_size_bytes, expected_modified_at).await
}
async fn delete_model_request(
    state: &CoreState,
    id: String,
    expected_size_bytes: u64,
    expected_modified_at: Option<String>,
) -> Result<Value, String> {
    state.require_download_history()?;
    // The GUI owns download registration and history even when files/settings
    // are deleted by the system owner. Keep its gate through the IPC operation.
    let _files = state.downloads.file_gate.lock().await;
    let downloads = state.model_deletion_downloads(&id)?;
    let result = if let Some(result) = service::forward::<Value>(&state.data_dir, "delete_model", json!({
        "id":id, "expectedSizeBytes":expected_size_bytes, "expectedModifiedAt":expected_modified_at,
    })).await {
        result?
    } else {
        let owned = state.clone();
        tauri::async_runtime::spawn_blocking(move || owned.delete_model_files(&id, expected_size_bytes, expected_modified_at))
            .await.map_err(|error| error.to_string())??
    };
    let owned = state.clone();
    tauri::async_runtime::spawn_blocking(move || owned.finish_model_deletion(result, &downloads))
        .await.map_err(|error| error.to_string())?
}
#[tauri::command]
async fn choose_directories(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Choose model folders").pick_folders(move |paths| {
        let paths = paths.unwrap_or_default().into_iter()
            .filter_map(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned()).collect();
        let _ = send.send(paths);
    });
    receive.await.map_err(|error| error.to_string())
}
#[tauri::command]
async fn choose_gguf_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .add_filter("GGUF model", &["gguf"])
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn start_runner(state: State<'_, CoreState>) -> Result<(), String> {
    change_runner(state.inner().clone(), true).await
}
#[tauri::command]
async fn dismiss_runner_error(state: State<'_, CoreState>, expected: String) -> Result<(), String> {
    if let Some(result) = service::forward(
        &state.data_dir,
        "dismiss_runner_error",
        json!({"expected":expected}),
    )
    .await
    {
        return result;
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.clear_runner_error(&expected))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn stop_runner(state: State<'_, CoreState>) -> Result<(), String> {
    change_runner(state.inner().clone(), false).await
}
async fn change_runner(state: CoreState, start: bool) -> Result<(), String> {
    state
        .gui_launch_start_pending
        .store(false, std::sync::atomic::Ordering::Release);
    let _action = RunnerAction::begin(&state, start)?;
    let _operation = state.gui_save_gate.lock().await;
    execute_runner_action(&state, start).await
}
fn take_pending_launch_start(state: &CoreState) -> bool {
    state
        .gui_launch_start_pending
        .swap(false, std::sync::atomic::Ordering::AcqRel)
        && state
            .gui_exit_state
            .load(std::sync::atomic::Ordering::Acquire)
            == 0
}
async fn run_runner_action(state: &CoreState, start: bool) -> Result<(), String> {
    let _action = RunnerAction::begin(state, start)?;
    execute_runner_action(state, start).await
}
struct RunnerAction(Arc<std::sync::atomic::AtomicU8>);
impl RunnerAction {
    fn begin(state: &CoreState, start: bool) -> Result<Self, String> {
        state
            .gui_runner_action
            .compare_exchange(
                0,
                if start { 1 } else { 2 },
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .map_err(|_| "A provider operation is already in progress")?;
        Ok(Self(state.gui_runner_action.clone()))
    }
}
impl Drop for RunnerAction {
    fn drop(&mut self) {
        self.0.store(0, std::sync::atomic::Ordering::Release);
    }
}
async fn execute_runner_action(state: &CoreState, start: bool) -> Result<(), String> {
    if start
        && state
            .gui_exit_state
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
    {
        return Err("hStudio is stopping the provider before quitting".into());
    }
    if start {
        service::start(state.clone()).await
    } else {
        stop_owned_runner(state.clone()).await
    }
}
#[tauri::command]
async fn get_lan_access(state: State<'_, CoreState>) -> Result<remote::LanStatus, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_lan_access", json!({})).await {
        return result;
    }
    Ok(remote::lan_status(&state).await)
}
#[tauri::command]
async fn inspect_repository_file(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<Value, String> {
    downloads::inspect_repository_file(&state.client, &repo, &file, &revision).await
}
#[tauri::command]
async fn list_api_keys(
    state: State<'_, CoreState>,
    scope: api_keys::ApiKeyScope,
) -> Result<Vec<api_keys::ApiKey>, String> {
    if let Some(result) =
        service::forward(&state.data_dir, "list_api_keys", json!({"scope":scope})).await
    {
        return result;
    }
    let data = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || api_keys::list_for(&data, scope))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn issue_api_key(
    state: State<'_, CoreState>,
    scope: api_keys::ApiKeyScope,
    name: String,
    id: Option<String>,
) -> Result<api_keys::IssuedKey, String> {
    if let Some(result) = service::forward(
        &state.data_dir,
        "issue_api_key",
        json!({"scope":scope,"name":name,"id":id}),
    )
    .await
    {
        return result;
    }
    let data = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || api_keys::issue(&data, scope, name, id))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn revoke_api_key(
    state: State<'_, CoreState>,
    scope: api_keys::ApiKeyScope,
    id: String,
) -> Result<(), String> {
    if let Some(result) = service::forward(
        &state.data_dir,
        "revoke_api_key",
        json!({"scope":scope,"id":id}),
    )
    .await
    {
        return result;
    }
    let data = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || api_keys::revoke(&data, scope, &id))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn tailscale_setup_status(
    remote: State<'_, Arc<chat_remote::ChatRemote>>,
) -> Result<connection_setup::SetupStatus, String> {
    let status = connection_setup::tailscale_setup_status().await?;
    if status.tailscale_state == "Running" && status.tailscale_ip.is_some() {
        remote.refresh_network().await?;
    }
    Ok(status)
}
#[tauri::command]
async fn setup_tailscale(
    remote: State<'_, Arc<chat_remote::ChatRemote>>,
    state: State<'_, CoreState>,
) -> Result<connection_setup::SetupStatus, String> {
    let mut status = connection_setup::setup_tailscale(&state.resources).await?;
    if status.tailscale_state == "Running" && status.tailscale_ip.is_some() {
        let settings = state.settings_snapshot()?;
        if settings.runner_before_login {
            connection_setup::prepare_before_login_network(&settings, &state.resources).await?;
            status = connection_setup::tailscale_setup_status().await?;
        }
        remote.refresh_network().await?;
    }
    Ok(status)
}
#[tauri::command]
async fn chat_storage_access(
    state: State<'_, CoreState>,
) -> Result<boot_diagnostics::BootDiagnostics, String> {
    let mut report = if let Some(result) = service::forward::<boot_diagnostics::BootDiagnostics>(
        &state.data_dir,
        "boot_access",
        json!({"storageOnly":true}),
    )
    .await
    {
        result?
    } else {
        let data = state.data_dir.clone();
        let settings = state.settings_snapshot()?;
        tokio::task::spawn_blocking(move || {
            boot_diagnostics::current_access(&data, &settings, Some(""), vec![])
        })
        .await
        .map_err(|error| error.to_string())?
    };
    report.issues.retain(|issue| issue.scope == boot_diagnostics::BootScope::Storage && issue.blocks_now);
    Ok(report)
}
#[tauri::command]
async fn boot_diagnostics(
    state: State<'_, CoreState>,
) -> Result<boot_diagnostics::BootDiagnostics, String> {
    let data = state.data_dir.clone();
    let projects = tokio::task::spawn_blocking(move || {
        boot_diagnostics::configured_project_directories(&data)
    })
    .await
    .map_err(|error| error.to_string())?;
    let mut report =
        boot_diagnostics::inspect(&state.data_dir, &state.settings_snapshot()?, projects).await;
    // The boot row contains only startup limitations. A missing model or broken
    // chat store in both modes belongs to that feature, not boot configuration.
    let desktop_failures: Vec<_> = report.issues.iter().filter(|issue| issue.blocks_now).filter_map(|issue| issue.resource_path.clone()).collect();
    report.issues.retain(|issue| !issue.blocks_now);
    if let Some(result) = service::forward::<boot_diagnostics::BootDiagnostics>(
        &state.data_dir,
        "boot_access",
        json!({}),
    )
    .await
    {
        let access = result?;
        report
            .issues
            .extend(access.issues.into_iter().filter(|issue| {
                issue
                    .resource_path
                    .as_ref()
                    .is_some_and(|path| !desktop_failures.contains(path))
            }));
    }
    Ok(report)
}
#[tauri::command]
async fn resolve_boot_issue(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    id: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let report = boot_diagnostics(state).await?;
    let action = report.issues.into_iter().find(|issue| issue.id == id)
        .and_then(|issue| issue.action).ok_or("This issue no longer requires an action. Reopen Settings to refresh its status.")?;
    app.opener().open_url(action.url, None::<&str>).map_err(|error| error.to_string())
}
#[tauri::command]
async fn system_service_status(
    state: State<'_, CoreState>,
) -> Result<service::SystemServiceStatus, String> {
    Ok(service::status(&state).await)
}
async fn set_login_startup(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if app
            .autolaunch()
            .is_enabled()
            .map_err(|error| error.to_string())?
            != enabled
        {
            if enabled {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            }
            .map_err(|error| format!("Could not update app login startup: {error}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn remove_boot_service(
    app: tauri::AppHandle,
    state: CoreState,
) -> Result<service::SystemServiceStatus, String> {
    service::require_stopped(&state).await?;
    service::shutdown_owner_if_idle(state.clone()).await?;
    let mut status = service::remove(state.clone())
        .await
        .map_err(|error| error.message)?;
    let owner = state.clone();
    if let Err(error) =
        tauri::async_runtime::spawn_blocking(move || owner.complete_service_removal())
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result)
    {
        // Native removal is committed. Keep ordinary mode reflected in memory;
        // never silently reinstall it because a later preferences write failed.
        let mut settings = state.settings_snapshot()?;
        settings.runner_before_login = false;
        if let Some(previous) = settings.boot_desktop_startup.take() {
            previous.restore(&mut settings);
        }
        state.adopt_settings(settings)?;
        let warning = format!("The system service was removed, but startup preferences could not be saved: {error}. Save Settings before closing the app.");
        state.log("warning", warning.clone());
        status.warning = Some(match status.warning {
            Some(previous) => format!("{previous}. {warning}"),
            None => warning,
        });
    }
    if let Err(error) = set_login_startup(app.clone(), state.settings_snapshot()?.app_autostart).await {
        let warning = format!("The system service was removed, but the app's login entry could not be reconciled: {error}");
        status.warning = Some(match status.warning {
            Some(prior) => format!("{prior}. {warning}"),
            None => warning,
        });
    }
    if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
        if let Err(error) = remote.reconcile().await { state.log("error", error); }
    }
    Ok(status)
}

#[tauri::command]
async fn install_system_service(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    enabled: bool,
) -> Result<service::SystemServiceStatus, String> {
    let state = state.inner().clone();
    let _action = RunnerAction::begin(&state, false)?;
    let _operation = state.gui_save_gate.lock().await;
    state
        .gui_launch_start_pending
        .store(false, std::sync::atomic::Ordering::Release);
    service::require_stopped(&state).await?;
    if !enabled {
        return remove_boot_service(app, state.clone()).await;
    }

    let previous = state.settings_snapshot()?;
    if previous.runner_before_login { service::shutdown_owner_if_idle(state.clone()).await?; }
    let mut next = previous.clone();
    if !previous.runner_before_login && next.boot_desktop_startup.is_none() {
        next.boot_desktop_startup = Some(settings::DesktopStartup::capture(&previous));
    }
    next.runner_before_login = true;
    apply_startup_policy(&mut next);
    let startup_change = login_startup_change(&previous, &next, cfg!(debug_assertions))?;
    let handle = app.clone();
    let login_was_enabled =
        tauri::async_runtime::spawn_blocking(move || handle.autolaunch().is_enabled())
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
    let local_agent = app.state::<Arc<agent::AgentManager>>().inner().clone();
    local_agent.prepare_service_handoff()?;
    if let Err(error) = connection_setup::prepare_before_login_network(&previous, &state.resources).await {
        let _ = local_agent.cancel_service_handoff();
        return Err(error);
    }
    if let Some(enable) = startup_change {
        if let Err(error) = set_login_startup(app.clone(), enable).await {
            let _ = local_agent.cancel_service_handoff();
            return Err(error);
        }
    }
    if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
        remote.stop_local().await;
    }

    // Save the user's ordinary startup choices before native setup reconciles
    // its own boot flag. The native transaction still owns applying that flag.
    let mut staged = previous.clone();
    staged.boot_desktop_startup = next.boot_desktop_startup;
    let owner = state.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || owner.persist_settings_with_intent(staged, true, None))
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result)
    {
        Ok(_) => service::install(state.clone(), true).await,
        Err(error) => Err(error),
    };
    if let Err(mut failure) = result {
        let uncertain = state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire);
        let native = service::system_status(&state.data_dir).await;
        if !uncertain && !native.enabled {
            let owner = state.clone();
            if let Err(error) =
                tauri::async_runtime::spawn_blocking(move || owner.persist_settings_with_intent(previous, true, None))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result)
            {
                failure = format!(
                    "{failure}. Could not restore desktop preferences: {error}"
                );
            }
        }
        if !uncertain && !native.enabled {
            let _ = local_agent.cancel_service_handoff();
            if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
                if let Err(error) = remote.reconcile().await { state.log("error", error); }
            }
        }
        if !uncertain && native.enabled {
            // The known owner is still the service, even when repair was
            // cancelled. End the transition so passive chat and a later Start
            // are not left behind a permanent handoff gate.
            local_agent.finish_service_handoff();
        }
        let restore_login = if uncertain || native.enabled {
            state.settings_snapshot()?.app_autostart
        } else {
            login_was_enabled
        };
        if let Err(error) = set_login_startup(app.clone(), restore_login).await {
            return Err(format!(
                "{failure}. Could not restore app login startup: {error}"
            ));
        }
        return Err(failure);
    }
    local_agent.finish_service_handoff();
    if let Some(remote) = app.try_state::<Arc<chat_remote::ChatRemote>>() {
        if let Err(error) = remote.reconcile().await { state.log("error", error); }
    }
    result
}
#[tauri::command]
async fn search_models(
    state: State<'_, CoreState>,
    query: String,
    cursor: Option<String>,
    scope: Option<String>,
) -> Result<Value, String> {
    downloads::search_scoped(&state.client, &query, cursor.as_deref(), scope.as_deref()).await
}
#[tauri::command]
async fn image_model_options(
    state: State<'_, CoreState>,
    repo: String,
) -> Result<Vec<downloads::images::ImageDownloadOption>, String> {
    downloads::images::options(&state.client, &repo).await
}
#[tauri::command]
async fn start_image_model_download(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
    id: String,
) -> Result<DownloadJob, String> {
    if state.gui_exit_state.load(std::sync::atomic::Ordering::Acquire) != 0 {
        return Err("hStudio is preparing to quit".into());
    }
    let directory = state.settings_snapshot()?.download_directory;
    if directory.is_empty() {
        return Err("Choose a download folder in Settings first".into());
    }
    downloads::images::start(
        state.downloads.clone(),
        state.client.clone(),
        PathBuf::from(directory),
        repo,
        file,
        revision,
        id,
    )
    .await
}
#[tauri::command]
async fn remove_image_model(state: State<'_, CoreState>, id: String) -> Result<(), String> {
    state.require_download_history()?;
    let _download_files = state.downloads.file_gate.lock().await;
    downloads::images::check_removal(&state.downloads, &id)?;
    let saved = if let Some(result) = service::forward::<settings::Settings>(&state.data_dir, "remove_image_model", json!({"id":id})).await {
        result?
    } else {
        let core = state.inner().clone();
        let selected = id.clone();
        tauri::async_runtime::spawn_blocking(move || core.delete_image_model_files(&selected)).await.map_err(|error| error.to_string())??
    };
    state.adopt_settings(saved)?;
    if let Err(error) = downloads::images::finish_removal(&state.downloads, &id) {
        state.log("warning", format!("Model deleted, but download history could not be updated: {error}"));
    }
    Ok(())
}
#[tauri::command]
async fn list_repository_files(state: State<'_, CoreState>, repo: String) -> Result<Value, String> {
    let mut files = downloads::repository(&state.client, &repo, None).await?["files"].clone();
    let settings = state.settings_snapshot()?;
    let models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    library::annotate_downloads(
        &mut files,
        &models,
        Path::new(&settings.download_directory),
        &repo,
    );
    Ok(files)
}
#[tauri::command]
async fn start_download(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<DownloadJob, String> {
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("hStudio is preparing to quit".into());
    }
    let directory = state.settings_snapshot()?.download_directory;
    if directory.is_empty() {
        return Err("Choose a download folder in Settings first".into());
    }
    let local_models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    downloads::start(
        state.downloads.clone(),
        state.client.clone(),
        PathBuf::from(directory),
        repo,
        file,
        revision,
        local_models,
    )
    .await
}
#[tauri::command]
async fn model_auxiliaries(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<Value, String> {
    let settings = state.settings_snapshot()?;
    let models = state.library.lock().map_err(|_| "Library state unavailable")?.clone();
    downloads::auxiliaries::discover(&state.downloads, &state.client, Path::new(&settings.download_directory), &repo, &file, &revision, &models).await
}
#[tauri::command]
async fn start_model_download(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
    vision: Option<String>,
    acceleration: Option<String>,
) -> Result<(), String> {
    if state.gui_exit_state.load(std::sync::atomic::Ordering::Acquire) != 0 {
        return Err("hStudio is preparing to quit".into());
    }
    let directory = state.settings_snapshot()?.download_directory;
    if directory.is_empty() {
        return Err("Choose a download folder in Settings first".into());
    }
    let models = state.library.lock().map_err(|_| "Library state unavailable")?.clone();
    downloads::auxiliaries::start_bundle(state.downloads.clone(), state.client.clone(), PathBuf::from(directory),
        repo, file, revision, vision, acceleration, models).await
}
#[tauri::command]
async fn profile_auxiliaries(state: State<'_, CoreState>, model_path: String) -> Result<Value, String> {
    let downloads = state.downloads.clone();
    let models = state.library.lock().map_err(|_| "Library state unavailable")?.clone();
    tauri::async_runtime::spawn_blocking(move || downloads::auxiliaries::profile(&downloads, &model_path, &models))
        .await.map_err(|error| error.to_string())?
}
#[tauri::command]
async fn cancel_download(state: State<'_, CoreState>, id: String) -> Result<(), String> {
    state.downloads.pause(&id).await
}
#[tauri::command]
async fn remove_download(state: State<'_, CoreState>, id: String, progress: tauri::ipc::Channel<downloads::RemovalProgress>) -> Result<(), String> {
    downloads::remove(state.downloads.clone(), id, move |update| { let _ = progress.send(update); }).await
}
#[tauri::command]
async fn resume_download(state: State<'_, CoreState>, id: String) -> Result<DownloadJob, String> {
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("hStudio is preparing to quit".into());
    }
    let models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    downloads::resume(state.downloads.clone(), state.client.clone(), id, models).await
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--autostart"])
                .build(),
        )
        .setup(|app| {
            desktop_menu::install(app)?;
            #[cfg(not(target_os = "macos"))]
            if let Some(window) = app.get_webview_window("main") {
                window.set_decorations(false)?;
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_shadow(true);
            }
            let data = app.path().app_data_dir()?;
            let resources = app.path().resource_dir()?;
            let mut state = CoreState::new(data, resources).map_err(std::io::Error::other)?;
            // The visible desktop owns the queue. Headless CoreState instances
            // keep a nonpersistent Downloads value and never overwrite its journal.
            state.downloads = Arc::new(Downloads::pending(&state.data_dir));
            let restore_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let directory = restore_state.data_dir.clone();
                let loaded =
                    tauri::async_runtime::spawn_blocking(move || Downloads::load(&directory))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|result| result);
                let result = loaded.and_then(|loaded| {
                    if let Some(warning) = &loaded.restore_warning {
                        restore_state.log("warning", warning.clone());
                    }
                    restore_state.downloads.restore_into(loaded)
                });
                if let Err(error) = result {
                    restore_state.log("error", error.clone());
                    if let Ok(mut stored) = restore_state.download_restore_error.lock() {
                        *stored = Some(error);
                    }
                }
            });
            let settings = state.settings_snapshot().map_err(std::io::Error::other)?;
            if let Some(window) = app.get_webview_window("main") {
                let theme = match settings.theme {
                    settings::AppTheme::System => None,
                    settings::AppTheme::Light => Some(tauri::Theme::Light),
                    settings::AppTheme::Dark => Some(tauri::Theme::Dark),
                };
                let _ = window.set_theme(theme);
                // Linux reserves a transparent perimeter for the window shadow.
                #[cfg(not(target_os = "linux"))]
                {
                    let light = theme.or_else(|| window.theme().ok()) == Some(tauri::Theme::Light);
                    let color = if light { tauri::webview::Color(237, 237, 240, 255) }
                        else { tauri::webview::Color(20, 20, 20, 255) };
                    let _ = window.set_background_color(Some(color));
                }
            }
            let agent_manager =
                Arc::new(agent::AgentManager::new(&state.data_dir).map_err(std::io::Error::other)?);
            app.manage(agent_manager.clone());
            let chat_remote =
                chat_remote::ChatRemote::new(state.clone(), agent_manager, app.handle().clone())
                    .map_err(std::io::Error::other)?;
            app.manage(chat_remote.clone());
            agent_commands::relay_service_events(app.handle().clone(), state.clone());
            let chat_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let mut last_error = None;
                loop {
                    let Ok(_settings) = chat_state.gui_save_gate.try_lock() else {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        continue;
                    };
                    let boot = chat_state.settings_snapshot().is_ok_and(|settings| settings.runner_before_login);
                    let service_owned = boot || service::daemon_available(&chat_state.data_dir);
                    if !service_owned {
                        if let Err(error) = remote::sync(&chat_state).await { chat_state.log("error", error); }
                    }
                    let error = chat_remote.reconcile().await.err();
                    if error != last_error {
                        if let Some(error) = &error { chat_state.log("error", error.clone()); }
                        last_error = error;
                    }
                    drop(_settings);
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            });
            app.manage(state.clone());
            let startup_state = state.clone();
            let login = std::env::args().any(|a| a == "--autostart");
            let start_on_launch = settings.runner_autostart && (!login || settings.app_autostart);
            state
                .gui_launch_start_pending
                .store(start_on_launch, std::sync::atomic::Ordering::Release);
            let startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = scan_current_owner(startup_state.clone()).await { startup_state.log("error", error); }
                let integration = service::status(&startup_state).await;
                if startup_state
                    .settings_snapshot()
                    .is_ok_and(|settings| settings.runner_before_login)
                    && (!integration.installed || !integration.control_ready)
                {
                    startup_state
                        .gui_launch_start_pending
                        .store(false, std::sync::atomic::Ordering::Release);
                    // Show a boot-service error without blocking ordinary app features.
                    if let Some(window) = startup_handle.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                    return;
                }
                if start_on_launch {
                    let _operation = startup_state.gui_save_gate.lock().await;
                    if take_pending_launch_start(&startup_state) {
                        if let Err(error) = run_runner_action(&startup_state, true).await {
                            startup_state.log("error", error);
                        }
                    }
                }
            });
            let tray_ok = match tray::install(app, state.clone()) {
                Ok(()) => true,
                Err(error) => {
                    state.log(
                        "warning",
                        format!("Tray unavailable; window will remain visible: {error}"),
                    );
                    false
                }
            };
            app.state::<CoreState>()
                .tray_available
                .store(tray_ok, std::sync::atomic::Ordering::Relaxed);
            if tray_ok && login && (settings.start_minimized || !settings.app_autostart) {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<CoreState>();
                let tray = state
                    .settings_snapshot()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(false);
                if tray
                    && state
                        .tray_available
                        .load(std::sync::atomic::Ordering::Relaxed)
                {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    api.prevent_close();
                    request_app_quit(app.clone());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            application_icon::application_icon,
            desktop_chrome::align_window_controls,
            desktop_context_menu::show_system_context_menu,
            updates::app_update_status,
            updates::check_app_update,
            updates::download_app_update,
            updates::install_app_update,
            power_access::set_power_access,
            get_settings,
            save_settings,
            get_snapshot,
            scroll_pointer::get_scroll_pointer,
            runtime_devices,
            acceleration_commands::acceleration_status,
            acceleration_commands::start_acceleration_setup,
            acceleration_commands::cancel_acceleration_setup,
            acceleration_commands::acceleration_prompt_dismissed,
            acceleration_commands::set_acceleration_prompt_dismissed,
            scan_models,
            delete_model,
            choose_directories,
            choose_gguf_file,
            start_runner,
            stop_runner,
            provider_control::provider_models,
            provider_control::load_provider_model,
            provider_control::unload_provider_model,
            dismiss_runner_error,
            search_models,
            image_model_options,
            start_image_model_download,
            remove_image_model,
            list_repository_files,
            start_download,
            model_auxiliaries,
            start_model_download,
            profile_auxiliaries,
            cancel_download,
            resume_download,
            remove_download,
            get_lan_access,
            inspect_repository_file,
            list_api_keys,
            issue_api_key,
            revoke_api_key,
            connection_setup::connection_setup_status,
            connection_setup::enable_ssh_server,
            tailscale_setup_status,
            setup_tailscale,
            system_service_status,
            boot_diagnostics,
            chat_storage_access,
            resolve_boot_issue,
            install_system_service,
            agent_commands::get_connection_identity,
            agent_commands::integration_catalog_entry,
            agent_commands::integration_skills,
            agent_commands::image_generation_skill_get,
            agent_commands::image_generation_skill_save,
            agent_commands::integration_import_skill,
            agent_commands::integration_delete_skill,
            marketplace_commands::marketplaces_list,
            marketplace_commands::marketplaces_save,
            marketplace_commands::marketplaces_remove,
            marketplace_commands::marketplaces_reorder,
            marketplace_commands::marketplaces_sync,
            marketplace_commands::marketplaces_refresh,
            marketplace_commands::marketplace_entries,
            marketplace_commands::marketplace_install,
            marketplace_commands::marketplace_detail,
            marketplace_commands::marketplace_installed,
            marketplace_commands::marketplace_uninstall,
            marketplace_commands::marketplace_set_enabled,
            marketplace_commands::integration_skill_detail,
            marketplace_commands::integration_set_skill_enabled,
            marketplace_commands::integration_set_enabled,
            marketplace_commands::marketplaces_choose_file,
            marketplace_commands::integration_choose_icon,
            agent_commands::agent_read_artifact,
            agent_commands::agent_open_reference,
            agent_commands::agent_reveal_reference,
            agent_commands::agent_save_artifact,
            agent_commands::agent_reveal_artifact,
            agent_commands::chat_pick_attachments,
            agent_commands::chat_read_attachments,
            agent_commands::chat_reveal_attachment,
            agent_commands::integrations_authenticate,
            agent_commands::integrations_search_catalog,
            agent_commands::integrations_list,
            agent_commands::integrations_save,
            agent_commands::integrations_save_credentials,
            agent_commands::integrations_delete,
            agent_commands::integrations_check,
            agent_commands::agent_sessions,
            agent_commands::agent_projects,
            agent_commands::agent_save_project,
            agent_commands::agent_delete_project,
            agent_commands::agent_set_project,
            agent_commands::agent_session,
            agent_commands::agent_draft,
            agent_commands::agent_create,
            agent_commands::agent_configure,
            agent_commands::agent_delete,
            agent_commands::agent_rename,
            agent_commands::agent_external_models,
            agent_commands::agent_refresh_external_model,
            agent_commands::agent_save_external_model,
            agent_commands::agent_delete_external_model,
            agent_commands::agent_estimate,
            agent_commands::agent_skills,
            agent_commands::agent_pending_approval,
            agent_commands::agent_cancel,
            agent_commands::agent_approve,
            agent_commands::agent_send,
            chat_remote::chat_remote_status,
            chat_remote::set_chat_remote_enabled,
            chat_remote::chat_remote_pairing,
            chat_remote::chat_remote_revoke,
            agent_commands::choose_agent_directory,
        ]);
    let app = builder
        .build(tauri::generate_context!())
        .expect("Could not start hStudio");
    app.run(|app, event| match event {
        tauri::RunEvent::ExitRequested { api, .. } => {
            if app
                .state::<CoreState>()
                .gui_exit_state
                .load(std::sync::atomic::Ordering::Acquire)
                != 2
            {
                api.prevent_exit();
                request_app_quit(app.clone());
            }
        }
        tauri::RunEvent::Exit => {
            agent_commands::cancel_all(app);
            let _ = app.state::<CoreState>().stop_runner();
        }
        _ => {}
    });
}

#[cfg(test)]
mod empty_provider_tests;

#[cfg(test)]
mod core_tests {
    use super::*;

    #[tokio::test]
    async fn image_default_deletion_is_coordinated_with_active_use_and_rollback() {
        let root = std::env::temp_dir().join(format!("hstudio-default-image-delete-{}", uuid::Uuid::new_v4()));
        let model = image_generation::fake_model(&root.join("runtime"));
        let folder = root.join("models");
        let id = downloads::images::test_image_install(&folder, &model.weights).await;
        let state = CoreState::new(root.join("data"), root.join("runtime")).unwrap();
        let mut settings = state.settings_snapshot().unwrap();
        settings.model_directories = vec![folder.to_string_lossy().into()];
        settings.download_directory = folder.to_string_lossy().into();
        state.persist_settings(settings).unwrap();
        state.scan().unwrap();
        let previous = state.settings_snapshot().unwrap();
        assert_eq!(previous.image_profiles.len(), 1);
        assert!(previous.image_profiles[0].is_default);
        let mut stale_preferences = previous.clone();
        stale_preferences.image_profiles.clear();
        assert_eq!(state.persist_settings_with_intent(stale_preferences, true, None).unwrap(), previous);
        let active = image_tasks::lock_model_files(&state, false).unwrap();
        assert!(state.delete_image_model_files(&id).unwrap_err().contains("Wait for the image model"));
        assert_eq!(state.settings_snapshot().unwrap(), previous);
        assert!(downloads::images::library_resolve(&previous, &id).is_ok());
        let mut hidden = previous.clone();
        hidden.image_profiles[0].enabled = false;
        hidden.image_profiles[0].name = "Renamed".into();
        state.persist_settings_with_intent(hidden.clone(), false, Some(&hidden.image_profiles[0].id)).unwrap();
        drop(active);
        let saved_path = state.data_dir.join("settings.json");
        std::fs::remove_file(&saved_path).unwrap();
        std::fs::create_dir(&saved_path).unwrap();
        assert!(state.delete_image_model_files(&id).is_err());
        assert_eq!(state.settings_snapshot().unwrap(), hidden);
        assert!(downloads::images::library_resolve(&hidden, &id).is_ok());
        std::fs::remove_dir(&saved_path).unwrap();
        state.delete_image_model_files(&id).unwrap();
        assert!(state.settings_snapshot().unwrap().image_profiles.is_empty());
        assert!(downloads::images::library_installed(&hidden).is_empty());
        state.scan().unwrap();
        assert!(state.settings_snapshot().unwrap().image_profiles.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resident_model_metrics_combine_counters_and_compute_time_without_losing_a_child() {
        let first = "llamacpp:tokens_predicted_total 100\nllamacpp:tokens_predicted_seconds_total 10\nllamacpp:predicted_tokens_seconds 10\nllamacpp:prompt_tokens_total 200\nllamacpp:prompt_seconds_total 2\nllamacpp:requests_processing 1\nllamacpp:requests_deferred 0\n".to_owned();
        let second = "llamacpp:tokens_predicted_total 100\nllamacpp:tokens_predicted_seconds_total 2\nllamacpp:predicted_tokens_seconds 50\nllamacpp:prompt_tokens_total 100\nllamacpp:prompt_seconds_total 2\nllamacpp:requests_processing 0\nllamacpp:requests_deferred 2\n".to_owned();
        let combined = aggregate_model_metrics(&[first.clone(),second]);
        assert_eq!(combined["totalGeneratedTokens"],200.0);
        assert_eq!(combined["requestsProcessing"],1.0);
        assert_eq!(combined["requestsDeferred"],2.0);
        assert!((combined["generationTokensPerSecond"].as_f64().unwrap()-200.0/12.0).abs()<0.0001);
        assert_eq!(combined["promptTokensPerSecond"],75.0);
        let missing = aggregate_model_metrics(&[first.clone(),String::new()]);
        assert!(missing["generationTokensPerSecond"].is_null());
        assert!(missing["requestsProcessing"].is_null());
        assert!(missing["totalGeneratedTokens"].is_null());
        assert_eq!(aggregate_model_metrics(std::slice::from_ref(&first)),parse_metrics(&first));
        assert!(aggregate_model_metrics(&[])["generationTokensPerSecond"].is_null());
    }

    #[tokio::test]
    async fn desktop_snapshots_keep_local_ownership_without_a_boot_service() {
        let root = std::env::temp_dir().join(format!("hstudio-local-owner-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("missing-resources")).unwrap();
        let mut settings = state.settings_snapshot().unwrap();
        settings.api_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        state.persist_settings(settings).unwrap();
        assert_eq!(desktop_snapshot(&state).await.unwrap()["runner"]["ownerConnected"], true);
        state.start_runner().unwrap();
        let running = desktop_snapshot(&state).await.unwrap();
        assert_eq!(running["runner"]["ownerConnected"], true);
        assert_eq!(running["runner"]["active"], true);
        state.stop_runner().unwrap();
        assert_eq!(desktop_snapshot(&state).await.unwrap()["runner"]["ownerConnected"], true);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn desktop_snapshots_do_not_hide_missing_or_uncertain_service_ownership() {
        let root = std::env::temp_dir().join(format!("hstudio-missing-owner-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("missing-resources")).unwrap();
        state.gui_service_uncertain.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(desktop_snapshot(&state).await.unwrap()["runner"]["ownerConnected"], false);
        state.gui_service_uncertain.store(false, std::sync::atomic::Ordering::Release);
        let mut settings = state.settings_snapshot().unwrap();
        settings.runner_before_login = true;
        state.persist_settings(settings).unwrap();
        assert_eq!(desktop_snapshot(&state).await.unwrap()["runner"]["ownerConnected"], false);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn empty_exposure_starts_healthy_without_an_engine_or_failure() {
        let root = std::env::temp_dir().join(format!("hstudio-empty-provider-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("missing-resources")).unwrap();
        let mut settings = state.settings_snapshot().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        settings.api_port = port;
        state.persist_settings(settings).unwrap();
        state.start_runner().unwrap();
        { let mut runner = state.runner.lock().unwrap(); assert!(runner.running()); assert!(runner.child.is_none()); assert!(runner.last_error.is_none()); }
        let url = format!("http://127.0.0.1:{port}");
        let health = state.client.get(format!("{url}/health")).send().await.unwrap();
        assert!(health.status().is_success());
        let models: Value = state.client.get(format!("{url}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert_eq!(models["data"], json!([]));
        let reply = state.client.post(format!("{url}/v1/chat/completions")).json(&json!({"model":"missing","messages":[]})).send().await.unwrap();
        assert_eq!(reply.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(reply.json::<Value>().await.unwrap()["error"]["code"],"model_not_found");
        // A stale exposed reference is retained for recovery, but cannot
        // poison the healthy provider or become a callable API model.
        let mut unavailable = state.settings_snapshot().unwrap();
        unavailable.model_profiles.push(settings::ModelProfile { id:"missing".into(), api_alias:"missing".into(), model_path:root.join("missing.gguf").to_string_lossy().into(), ..Default::default() });
        let saved = state.persist_settings(unavailable).unwrap();
        assert_eq!(saved.model_profiles[0].id, "missing");
        assert!(crate::library::runtime_profiles(&saved).unwrap().is_empty());
        let models: Value = state.client.get(format!("{url}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert_eq!(models["data"], json!([]));
        let mut invalid = saved.clone(); invalid.model_profiles[0].gpu_layers = Some("invalid".into());
        assert!(state.persist_settings(invalid).is_err());
        assert_eq!(state.settings_snapshot().unwrap().model_profiles, saved.model_profiles);
        assert!(state.is_runner_running());
        assert!(state.client.get(format!("{url}/health")).send().await.unwrap().status().is_success());
        state.stop_runner().unwrap();
        assert!(!state.is_runner_running());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn service_removal_preserves_latest_data_and_restores_desktop_startup_choices() {
        let root =
            std::env::temp_dir().join(format!("ld-remove-settings-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
        let mut before = state.settings_snapshot().unwrap();
        before.close_to_tray = true;
        before.boot_desktop_startup = Some(settings::DesktopStartup::capture(&before));
        before.runner_before_login = true;
        let before = state.persist_settings(before).unwrap();
        let mut daemon_saved = before.clone();
        daemon_saved.context_size = 8192;
        settings::save(&root.join("settings.json"), &daemon_saved).unwrap();
        state.complete_service_removal().unwrap();
        let mut expected = daemon_saved;
        expected.runner_before_login = false;
        expected.app_autostart = false;
        expected.runner_autostart = false;
        expected.start_minimized = false;
        expected.boot_desktop_startup = None;
        assert!(expected.close_to_tray);
        assert_eq!(state.settings_snapshot().unwrap(), expected);
        assert_eq!(
            settings::load(&root.join("settings.json")).unwrap(),
            expected
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_inactive_boot_setup_preserves_existing_desktop_choices() {
        let root = std::env::temp_dir().join(format!("h-studio-remove-inactive-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
        let mut previous = state.settings_snapshot().unwrap();
        previous.app_autostart = true;
        previous.runner_autostart = true;
        let saved = state.persist_settings(previous).unwrap();
        state.complete_service_removal().unwrap();
        assert_eq!(state.settings_snapshot().unwrap(), saved);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_runner_starts_without_system_setup_and_blocks_live_mode_changes() {
        use std::os::unix::fs::PermissionsExt;
        tauri::async_runtime::block_on(async {
            let _isolation = remote::TEST_GATEWAY_LOCK.lock().await;
            let root =
                std::env::temp_dir().join(format!("ld-desktop-runner-{}", uuid::Uuid::new_v4()));
            let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
            let binary = root.join("fake bundled runtime");
            std::fs::write(&binary, "#!/bin/sh\nexec sleep 60\n").unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let model = root.join("model.gguf");
            let header = crate::library::test_gguf_descriptor();
            std::fs::write(&model, header).unwrap();
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let configuration = settings::Settings {
                api_port: port,
                runner_path: binary.to_string_lossy().into_owned(),
                model_directories: vec![root.to_string_lossy().into_owned()],
                download_directory: root.join("models").to_string_lossy().into_owned(),
                model_profiles: vec![settings::ModelProfile { id: "model".into(), api_alias: library::model_id(&model), name: "Model".into(), model_path: model.to_string_lossy().into_owned(), ..Default::default() }],
                ..Default::default()
            };
            state.persist_settings(configuration).unwrap();
            let desktop = service::SystemServiceStatus {
                supported: false,
                setup_required: false,
                installed: false,
                control_ready: false,
                enabled: false,
                active: false,
                mode: "desktop".into(),
                reason: None,
                warning: None,
            };
            service::start_with_status(state.clone(), desktop.clone())
                .await
                .unwrap();
            assert!(state.is_runner_running());
            let previous = state.settings_snapshot().unwrap();
            for setting in ["port", "runtime", "workaround"] {
                let mut changed = previous.clone();
                match setting {
                    "port" => changed.api_port += 1,
                    "runtime" => changed.runner_path = "different-provider".into(),
                    _ => changed.vulkan_memory_workaround = settings::VulkanMemoryWorkaround::On,
                }
                let error = state.persist_settings(changed).unwrap_err();
                assert!(error.contains("Stop the provider"));
                assert_eq!(state.settings_snapshot().unwrap(), previous);
            }
            // Budget edits for future loads keep the existing provider process.
            let pid = state.runner.lock().unwrap().child.as_ref().unwrap().id();
            for setting in ["ram-reserve", "ram-limit", "vram-limit"] {
                let mut changed = previous.clone();
                changed.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
                match setting {
                    "ram-reserve" => changed.memory_reserve_mib = 512,
                    "ram-limit" => changed.runner_memory_limit_mib = 8192,
                    _ => changed.runner_vram_limit_mib = 8192,
                }
                state.persist_settings(changed).unwrap();
                assert_eq!(
                    state.runner.lock().unwrap().child.as_ref().unwrap().id(),
                    pid
                );
                state.persist_settings(previous.clone()).unwrap();
            }
            for enabled in [true, false] {
                let error = service::install(state.clone(), enabled).await.unwrap_err();
                assert!(error.contains("Stop the provider"), "{error}");
            }
            assert!(
                !root.join("data/service").exists(),
                "ordinary Start must not stage/install OS helpers"
            );
            run_runner_action(&state, false).await.unwrap();
            assert!(!state.is_runner_running());
            service::start_with_status(state.clone(), desktop)
                .await
                .unwrap();
            run_runner_action(&state, false).await.unwrap();
            assert!(model.exists());
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn uncertain_service_removal_blocks_start_without_installing_or_running_anything() {
        tauri::async_runtime::block_on(async {
            let root =
                std::env::temp_dir().join(format!("ld-remove-uncertain-{}", uuid::Uuid::new_v4()));
            let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
            let error = service::start(state.clone()).await.unwrap_err();
            assert!(error.contains("could not be confirmed"), "{error}");
            assert!(!state.is_runner_running());
            assert!(!root.join("service/install-system-service.sh").exists());
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[tokio::test]
    async fn desktop_model_deletion_waits_for_its_download_gate_and_refuses_active_matching_jobs() {
        let root = std::env::temp_dir().join(format!("h-studio-delete-gate-{}", uuid::Uuid::new_v4()));
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let mut settings = state.settings_snapshot().unwrap();
        settings.model_directories = vec![models.to_string_lossy().into()];
        state.persist_settings(settings).unwrap();
        let header = crate::library::test_gguf_descriptor();
        std::fs::write(models.join("model.gguf"), &header).unwrap();
        let model = state.scan().unwrap().remove(0);
        let job = DownloadJob {
            id: "matching-active".into(),
            repo: "owner/model".into(),
            file: "model.gguf".into(),
            revision: "1".repeat(40),
            source_url: None,
            marketplace_source_id: Some("huggingface".into()),
            destination: model.path.clone(),
            status: "verifying".into(),
            downloaded_bytes: model.size_bytes,
            total_bytes: model.size_bytes,
            bytes_per_second: 0.0,
            component: None,
            verification: None,
            sha256: "a".repeat(64),
            error: None,
        };
        state
            .downloads
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job);
        let error = delete_model_request(
            &state,
            model.id.clone(),
            model.size_bytes,
            model.modified_at.clone(),
        )
        .await
        .unwrap_err();
        assert!(error.contains("Pause this model"));
        assert!(Path::new(&model.path).is_file());
        state.downloads.jobs.lock().unwrap().get_mut("matching-active").unwrap().status = "paused".into();
        let held = state.downloads.file_gate.lock().await;
        let target = state.clone();
        let selected = model.clone();
        let task = tokio::spawn(async move {
            delete_model_request(
                &target,
                selected.id,
                selected.size_bytes,
                selected.modified_at,
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!task.is_finished(), "Deletion must wait while download registration owns its gate");
        assert!(Path::new(&model.path).is_file());
        drop(held);
        task.await.unwrap().unwrap();
        assert!(!Path::new(&model.path).exists());
        assert!(state.downloads.jobs.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_a_model_removes_its_configs_but_preserves_other_models_using_it_as_a_draft() {
        let root =
            std::env::temp_dir().join(format!("h-studio-delete-core-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let models = root.join("models");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&models).unwrap();
        let header = crate::library::test_gguf_descriptor();
        let path = models.join("main.gguf");
        std::fs::write(&path, &header).unwrap();
        let other = models.join("other.gguf");
        std::fs::write(&other, &header).unwrap();
        let path = path.canonicalize().unwrap().to_string_lossy().to_string();
        let other = other.canonicalize().unwrap().to_string_lossy().to_string();
        let settings = settings::Settings {
            model_directories: vec![models.to_string_lossy().into()],
            download_directory: models.to_string_lossy().into(),
            model_profiles: vec![
                settings::ModelProfile {
                    id: "main".into(),
                    api_alias: "main".into(),
                    model_path: path.clone(),
                    ..Default::default()
                },
                settings::ModelProfile {
                    id: "other".into(),
                    api_alias: "other".into(),
                    model_path: other.clone(),
                    draft: Some(settings::DraftProfile {
                        model_path: path.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                settings::ModelProfile {
                    id: "keep".into(),
                    api_alias: "keep".into(),
                    model_path: other,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        settings::save(&data.join("settings.json"), &settings).unwrap();
        let state = CoreState::new(data.clone(), root.join("resources")).unwrap();
        let model = state
            .scan()
            .unwrap()
            .into_iter()
            .find(|m| m.path == path)
            .unwrap();
        assert!(state
            .delete_model("unknown", model.size_bytes, model.modified_at.clone())
            .is_err());
        std::fs::remove_file(data.join("settings.json")).unwrap();
        std::fs::create_dir(data.join("settings.json")).unwrap();
        assert!(state
            .delete_model(&model.id, model.size_bytes, model.modified_at.clone())
            .is_err());
        assert!(Path::new(&path).is_file());
        assert_eq!(state.settings_snapshot().unwrap().model_profiles.len(), 3);
        std::fs::remove_dir(data.join("settings.json")).unwrap();
        let result = state
            .delete_model(&model.id, model.size_bytes, model.modified_at)
            .unwrap();
        assert!(!Path::new(&path).exists());
        assert_eq!(result["models"].as_array().unwrap().len(), 1);
        assert_eq!(
            settings::load(&data.join("settings.json"))
                .unwrap()
                .model_profiles[0]
                .id,
            "other"
        );
        let saved = state.settings_snapshot().unwrap();
        assert_eq!(saved.model_profiles.len(), 2);
        assert!(saved.model_profiles[0].draft.is_none());
        assert_eq!(saved.model_profiles[0].acceleration_mode, Some(settings::AuxiliaryMode::Off));
        assert_eq!(saved.model_profiles[1].id, "keep");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn source_profile_saves_preserve_native_login_registration() {
        let previous = settings::Settings {
            app_autostart: true,
            runner_autostart: true,
            ..settings::Settings::default()
        };
        let mut next = previous.clone();
        next.context_size = 65536;
        next.runner_before_login = true;
        next.runner_autostart = false;
        assert_eq!(login_startup_change(&previous, &next, true).unwrap(), None);
        assert_eq!(login_startup_change(&previous, &next, false).unwrap(), None);
        next.app_autostart = false;
        let error = login_startup_change(&previous, &next, true).unwrap_err();
        assert!(error.contains("stable native build"), "{error}");
        assert_eq!(
            login_startup_change(&previous, &next, false).unwrap(),
            Some(false)
        );
        next.runner_autostart = false;
        assert!(login_startup_change(&previous, &next, true).is_err());
        assert!(login_startup_change(&next, &previous, true).is_err());
        assert_eq!(
            login_startup_change(&previous, &next, false).unwrap(),
            Some(false)
        );
        let mut with_runner = next.clone();
        with_runner.runner_autostart = true;
        assert_eq!(
            login_startup_change(&next, &with_runner, true).unwrap(),
            None
        );
        assert_eq!(
            login_startup_change(&next, &with_runner, false).unwrap(),
            None
        );
    }

    #[test]
    fn before_login_startup_immediately_forces_dependencies_and_off_restores_editability() {
        let root = std::env::temp_dir().join(format!(
            "h-studio-startup-policy-{}",
            uuid::Uuid::new_v4()
        ));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let initial = state.settings_snapshot().unwrap();
        assert!(!initial.runner_before_login);
        let mut next = initial;
        next.runner_before_login = true;
        next.app_autostart = false;
        next.start_minimized = false;
        next.runner_autostart = false;
        next.close_to_tray = false;
        let saved = state.persist_settings(next).unwrap();
        assert!(
            saved.app_autostart
                && saved.start_minimized
                && saved.runner_autostart
                && saved.close_to_tray
        );
        assert!(
            !state.is_runner_running(),
            "Configuring boot must not start inference"
        );
        assert_eq!(
            settings::load(&state.data_dir.join("settings.json")).unwrap(),
            saved
        );
        let mut disabled = saved;
        disabled.runner_before_login = false;
        disabled.app_autostart = false;
        disabled.runner_autostart = false;
        disabled.close_to_tray = false;
        let saved = state.persist_settings(disabled).unwrap();
        assert!(
            !saved.app_autostart
                && !saved.start_minimized
                && !saved.runner_autostart
                && !saved.close_to_tray
        );
        assert!(!state.is_runner_running());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_stop_cancels_deferred_startup_even_before_a_busy_action_finishes() {
        use std::sync::atomic::Ordering;
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir().join(format!(
                "h-studio-deferred-start-{}",
                uuid::Uuid::new_v4()
            ));
            let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
            state
                .gui_launch_start_pending
                .store(true, Ordering::Release);
            // Keep another action open so this test never contacts an installed
            // OS service. The actual manual Stop entry point must cancel pending
            // launch work before checking that action or waiting for settings.
            let active_action = RunnerAction::begin(&state, true).unwrap();
            let error = change_runner(state.clone(), false).await.unwrap_err();
            assert!(error.contains("already in progress"));
            drop(active_action);
            // The initial scan completes after the user's Stop request. This is
            // the same claim used by the real deferred startup task.
            let _operation = state.gui_save_gate.lock().await;
            assert!(!take_pending_launch_start(&state));
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn deferred_startup_is_consumed_once_and_never_claimed_while_quitting() {
        use std::sync::atomic::Ordering;
        let root =
            std::env::temp_dir().join(format!("h-studio-launch-claim-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        state
            .gui_launch_start_pending
            .store(true, Ordering::Release);
        assert!(take_pending_launch_start(&state));
        assert!(!take_pending_launch_start(&state));
        state
            .gui_launch_start_pending
            .store(true, Ordering::Release);
        state.gui_exit_state.store(1, Ordering::Release);
        assert!(!take_pending_launch_start(&state));
        state.gui_exit_state.store(0, Ordering::Release);
        assert!(!take_pending_launch_start(&state));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn runner_telemetry_preserves_desktop_downloads_and_files_after_stop() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root =
            std::env::temp_dir().join(format!("h-studio-file-owner-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let cancellation = Arc::new(AtomicBool::new(false));
        let job = DownloadJob {
            id: "desktop-download".into(),
            repo: "owner/model".into(),
            file: "model.gguf".into(),
            revision: "1".repeat(40),
            source_url: None,
            marketplace_source_id: Some("huggingface".into()),
            destination: root.join("model.gguf").to_string_lossy().into(),
            status: "downloading".into(),
            downloaded_bytes: 4096,
            total_bytes: 8192,
            bytes_per_second: 1024.0,
            component: None,
            verification: None,
            sha256: String::new(),
            error: None,
        };
        state
            .downloads
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job.clone());
        state
            .downloads
            .cancellations
            .lock()
            .unwrap()
            .insert(job.id.clone(), cancellation.clone());
        let mut telemetry = json!({
            "runner":{"state":"ready","pid":123}, "models":[{"id":"running-profile"}],
            "downloads":[{"id":"old-headless-job"}], "library":[{"id":"old-headless-file"}], "logs":[],
        });
        state.merge_desktop_files(&mut telemetry).unwrap();
        assert_eq!(telemetry["runner"]["pid"], 123);
        assert_eq!(telemetry["models"][0]["id"], "running-profile");
        assert_eq!(telemetry["downloads"][0]["id"], job.id);
        assert_eq!(telemetry["downloads"][0]["downloadedBytes"], 4096);
        assert!(telemetry["library"].as_array().unwrap().is_empty());
        state.stop_runner().unwrap();
        let (jobs, _) = state.file_snapshot().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].status, "downloading");
        assert!(
            !cancellation.load(Ordering::Acquire),
            "Stopping inference must not cancel an app download"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_transactions_preserve_unavailable_profiles_without_scanning_or_creating_mounts() {
        let root =
            std::env::temp_dir().join(format!("h-studio-persist-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let unavailable = root.join("not-mounted");
        let model = unavailable.join("model.gguf");
        let mut settings = state.settings_snapshot().unwrap();
        settings.model_directories = vec![unavailable.to_string_lossy().to_string()];
        settings.download_directory = unavailable.join("downloads").to_string_lossy().to_string();
        settings.model_profiles = vec![settings::ModelProfile {
            id: "kept".into(),
            api_alias: "offline-model".into(),
            model_path: model.to_string_lossy().to_string(),
            ..settings::ModelProfile::default()
        }];
        state.persist_settings(settings).unwrap();
        let mut workers = vec![];
        for index in 0..8 {
            let state = state.clone();
            workers.push(std::thread::spawn(move || {
                let mut next = state.settings_snapshot().unwrap();
                next.model_profiles[0].name = format!("Update {index}");
                state.persist_settings(next).unwrap();
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        let saved = settings::load(&state.data_dir.join("settings.json")).unwrap();
        assert_eq!(saved.model_profiles.len(), 1);
        assert_eq!(saved.model_profiles[0].api_alias, "offline-model");
        assert_eq!(
            saved.model_profiles,
            state.settings_snapshot().unwrap().model_profiles
        );
        assert!(!unavailable.exists());
        assert!(state.library.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn slow_runner_shutdown_keeps_snapshot_and_settings_reads_responsive() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("h-studio-responsive-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let binary = root.join("runner");
        std::fs::write(
            &binary,
            "#!/bin/sh\ntrap '' TERM\necho test-ready\nexec sleep 60\n",
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = root.join("model.gguf");
        let header = crate::library::test_gguf_descriptor();
        std::fs::write(&model, header).unwrap();
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let mut next = state.settings_snapshot().unwrap();
        next.api_port = port;
        next.runner_path = binary.to_string_lossy().to_string();
        next.model_directories = vec![root.to_string_lossy().to_string()];
        next.model_profiles = vec![settings::ModelProfile { id: "model".into(), api_alias: library::model_id(&model), name: "Model".into(), model_path: model.to_string_lossy().into_owned(), ..Default::default() }];
        state.persist_settings(next).unwrap();
        state.start_runner().unwrap();
        let ready = Instant::now();
        loop {
            if state
                .runner
                .lock()
                .unwrap()
                .logs
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.message == "test-ready")
            {
                break;
            }
            // Readiness is setup, not the responsiveness assertion below.
            // Parallel native telemetry and process tests can delay scheduling.
            assert!(ready.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        let worker_state = state.clone();
        let worker = std::thread::spawn(move || worker_state.stop_runner().unwrap());
        let waiting = Instant::now();
        while state
            .runner_transition
            .load(std::sync::atomic::Ordering::Acquire)
            != 2
        {
            assert!(waiting.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        assert_eq!(state.settings_snapshot().unwrap().api_port, port);
        assert!(state.endpoint().is_err());
        let snapshot = tauri::async_runtime::block_on(state.snapshot()).unwrap();
        assert_eq!(snapshot["runner"]["state"], "stopping");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "Background shutdown blocked monitoring"
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
