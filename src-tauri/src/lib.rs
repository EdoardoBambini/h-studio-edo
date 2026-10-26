mod downloads;
mod gguf;
mod library;
mod monitor;
mod runner;
pub mod settings;

use downloads::{DownloadJob, Downloads};
use library::LocalModel;
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

pub struct CoreState {
    pub settings: Mutex<settings::Settings>,
    pub data_dir: PathBuf,
    pub resources: PathBuf,
    pub client: Client,
    runner: Mutex<runner::Runner>,
    downloads: Arc<Downloads>,
    system: Mutex<sysinfo::System>,
    library: Mutex<Vec<LocalModel>>,
    tray_available: std::sync::atomic::AtomicBool,
    library_download_count: std::sync::atomic::AtomicUsize,
}
impl CoreState {
    pub fn new(data_dir: PathBuf, resources: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let settings = settings::load(&data_dir.join("settings.json"))?;
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("Llama-Deck/", env!("CARGO_PKG_VERSION")))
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
            settings: Mutex::new(settings),
            data_dir,
            resources,
            client,
            runner: Mutex::new(runner::Runner::default()),
            downloads: Arc::new(Downloads::default()),
            system: Mutex::new(sysinfo::System::new_all()),
            library: Mutex::new(vec![]),
            tray_available: std::sync::atomic::AtomicBool::new(false),
            library_download_count: std::sync::atomic::AtomicUsize::new(0),
        })
    }
    pub fn settings_snapshot(&self) -> Result<settings::Settings, String> {
        Ok(self
            .settings
            .lock()
            .map_err(|_| "Settings state unavailable")?
            .clone())
    }
    pub fn endpoint(&self) -> Result<String, String> {
        let mut runner = self.runner.lock().map_err(|_| "Runner state unavailable")?;
        if !runner.running() {
            return Err("Start the Llama Deck runner first".into());
        }
        runner
            .endpoint
            .clone()
            .ok_or("Runner has no endpoint".into())
    }
    pub fn start_runner(&self) -> Result<(), String> {
        let settings = self.settings_snapshot()?;
        self.runner
            .lock()
            .map_err(|_| "Runner state unavailable")?
            .start(&settings, &self.data_dir, &self.resources)
    }
    pub fn stop_runner(&self) -> Result<(), String> {
        self.runner
            .lock()
            .map_err(|_| "Runner state unavailable")?
            .stop()
    }
    fn log(&self, level: &str, message: String) {
        if let Ok(r) = self.runner.lock() {
            r.push(level, message);
        }
    }
    pub fn scan(&self) -> Result<Vec<LocalModel>, String> {
        let result = library::scan(&self.settings_snapshot()?);
        for warning in result.warnings {
            self.log("warning", warning);
        }
        let mut stored = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?;
        *stored = result.models.clone();
        Ok(result.models)
    }
    pub async fn snapshot(&self) -> Result<Value, String> {
        let settings = self.settings_snapshot()?;
        let (running, pid, endpoint, error, logs) = {
            let mut r = self.runner.lock().map_err(|_| "Runner state unavailable")?;
            let running = r.running();
            (
                running,
                r.child.as_ref().map(|c| c.id()),
                r.endpoint.clone(),
                r.last_error.clone(),
                r.logs
                    .lock()
                    .map(|v| v.iter().cloned().collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
        };
        let endpoint =
            endpoint.unwrap_or_else(|| format!("http://127.0.0.1:{}", settings.api_port));
        let mut health = false;
        let mut latency = None;
        let mut models = vec![];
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
                    if !health {
                        error = Some(format!("Runner HTTP {} (may still be loading)", r.status()));
                    }
                }
                Err(e) => {
                    error = Some(format!("Runner is starting or unavailable: {e}"));
                }
            }
            if health {
                match self
                    .client
                    .get(format!("{endpoint}/models"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => {
                        if let Ok(m) = r.json::<Value>().await {
                            if let Some(data) = m["data"].as_array() {
                                for m in data {
                                    let id = m["id"].as_str().unwrap_or("unknown");
                                    let state = m["status"]["value"].as_str().unwrap_or("unknown");
                                    models.push(json!({"id":id,"name":id,"path":m["path"],"state":state,"contextSize":m["meta"]["n_ctx"].as_u64().unwrap_or(settings.context_size as u64),"sizeBytes":m["meta"]["size"]}));
                                }
                            }
                        }
                    }
                    _ => {
                        error = Some("Bundled runner did not return its model catalog".into());
                    }
                }
                for m in &mut models {
                    if m["state"] != "loaded" && m["state"] != "sleeping" {
                        continue;
                    }
                    let model_id = m["id"].as_str().unwrap_or_default().to_string();
                    let id = model_id.as_str();
                    let (slot_response, metric_response, props_response) = tokio::join!(
                        self.client
                            .get(format!("{endpoint}/slots"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send(),
                        self.client
                            .get(format!("{endpoint}/metrics"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send(),
                        self.client
                            .get(format!("{endpoint}/props"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send()
                    );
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
                    if let Ok(r) = metric_response {
                        if r.status().is_success() {
                            if let Ok(text) = r.text().await {
                                metrics = parse_metrics(&text);
                            }
                        }
                    }
                    if let Ok(r) = props_response {
                        if r.status().is_success() {
                            if let Ok(v) = r.json::<Value>().await {
                                version = v["build_info"].clone();
                                if let Some(actual) =
                                    v["default_generation_settings"]["n_ctx"].as_u64()
                                {
                                    m["contextSize"] = json!(actual);
                                }
                            }
                        }
                    }
                }
            }
        }
        let system = {
            let mut sys = self
                .system
                .lock()
                .map_err(|_| "System telemetry unavailable")?;
            monitor::sample(&mut sys)
        };
        let gpu=system["gpus"].as_array().and_then(|a|a.iter().max_by_key(|g|g["memoryTotalBytes"].as_u64().unwrap_or(0))).map(|g|json!({"name":g["name"],"usagePercent":g["utilizationPercent"],"memoryUsedBytes":g["memoryUsedBytes"],"memoryTotalBytes":g["memoryTotalBytes"],"temperatureC":g["temperatureCelsius"],"powerWatts":null}));
        let downloads = self
            .downloads
            .jobs
            .lock()
            .map_err(|_| "Download state unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let completed = downloads.iter().filter(|j| j.status == "completed").count();
        if self
            .library_download_count
            .swap(completed, std::sync::atomic::Ordering::Relaxed)
            != completed
        {
            let _ = self.scan();
        }
        let library = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .clone();
        Ok(
            json!({"timestamp":chrono::Utc::now().to_rfc3339(),"runner":{"state":if health{"ready"}else if running{"starting"}else if error.is_some(){"error"}else{"stopped"},"endpoint":format!("{endpoint}/v1"),"version":version.as_str(),"pid":pid,"latencyMs":latency,"error":error,"runtimePath":runner::resolve_binary(&settings,&self.resources).ok().map(|p|p.to_string_lossy().to_string())},"system":{"hostname":system["hostname"].as_str().unwrap_or("This computer"),"os":system["os"].as_str().unwrap_or(std::env::consts::OS),"cpuName":system["cpuName"],"cpuPercent":system["cpuPercent"],"memoryUsedBytes":system["memoryUsedBytes"],"memoryTotalBytes":system["memoryTotalBytes"],"gpu":gpu},"models":models,"slots":slots,"metrics":metrics,"downloads":downloads,"library":library,"logs":logs}),
        )
    }
}
fn parse_metrics(text: &str) -> Value {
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
    json!({"generationTokensPerSecond":values.get("llamacpp:predicted_tokens_seconds"),"promptTokensPerSecond":values.get("llamacpp:prompt_tokens_seconds"),"requestsProcessing":values.get("llamacpp:requests_processing"),"requestsDeferred":values.get("llamacpp:requests_deferred"),"totalGeneratedTokens":values.get("llamacpp:tokens_predicted_total"),"source":if values.is_empty(){None}else{Some("llama.cpp /metrics; cumulative averages")}})
}

#[tauri::command]
fn get_settings(state: State<CoreState>) -> Result<settings::Settings, String> {
    state.settings_snapshot()
}
#[tauri::command]
fn save_settings(
    app: tauri::AppHandle,
    state: State<CoreState>,
    mut settings: settings::Settings,
) -> Result<settings::Settings, String> {
    let previous = state.settings_snapshot()?;
    if !settings.download_directory.is_empty()
        && !settings
            .model_directories
            .contains(&settings.download_directory)
    {
        settings
            .model_directories
            .push(settings.download_directory.clone());
    }
    let scanned = library::scan(&settings);
    settings.exposed_model_paths.retain(|path| {
        scanned
            .models
            .iter()
            .any(|m| m.path == *path && !m.auxiliary && m.error.is_none())
    });
    if state
        .runner
        .lock()
        .map_err(|_| "Runner unavailable")?
        .running()
        && (previous.api_port != settings.api_port
            || previous.exposed_model_paths != settings.exposed_model_paths
            || previous.context_size != settings.context_size
            || previous.gpu_layers != settings.gpu_layers
            || previous.device != settings.device
            || previous.amd_vulkan_workaround != settings.amd_vulkan_workaround
            || previous.runner_path != settings.runner_path)
    {
        return Err(
            "Stop the runner before changing its port, exposed models, or runtime settings".into(),
        );
    }
    settings::save(&state.data_dir.join("settings.json"), &settings)?;
    let result = if settings.app_autostart || settings.runner_autostart {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    if let Err(e) = result {
        let _ = settings::save(&state.data_dir.join("settings.json"), &previous);
        return Err(format!("Could not update login startup: {e}"));
    }
    *state.settings.lock().map_err(|_| "Settings unavailable")? = settings.clone();
    state.scan()?;
    Ok(settings)
}
#[tauri::command]
async fn get_snapshot(state: State<'_, CoreState>) -> Result<Value, String> {
    state.snapshot().await
}
#[tauri::command]
async fn scan_models(state: State<'_, CoreState>) -> Result<Vec<LocalModel>, String> {
    state.scan()
}
#[tauri::command]
async fn choose_directories(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .set_title("Choose model folders")
            .blocking_pick_folders()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn start_runner(state: State<'_, CoreState>) -> Result<(), String> {
    state.start_runner()
}
#[tauri::command]
async fn stop_runner(state: State<'_, CoreState>) -> Result<(), String> {
    state.stop_runner()
}
#[tauri::command]
async fn model_action(
    state: State<'_, CoreState>,
    model_id: String,
    action: String,
) -> Result<(), String> {
    if !["load", "unload"].contains(&action.as_str()) {
        return Err("Unknown model action".into());
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    let endpoint = state.endpoint()?;
    let response = state
        .client
        .post(format!("{endpoint}/models/{action}"))
        .json(&json!({"model":&model_id}))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "Model {action} failed ({status}): {}",
            text.chars().take(1000).collect::<String>()
        ));
    }
    if action == "load" {
        let mut last_status = "waiting for model readiness".to_string();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!("Model did not become ready within 180 seconds ({last_status}). Check the runner logs"));
            }
            // Readiness belongs to the managed child, not merely the router's
            // acceptance response. Monitoring never autoloads another model.
            state
                .endpoint()
                .map_err(|e| format!("Runner stopped while loading the model: {e}"))?;
            match state
                .client
                .get(format!("{endpoint}/models"))
                .timeout(remaining.min(Duration::from_secs(3)))
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => {
                    if let Ok(catalog) = response.json::<Value>().await {
                        if let Some(model) = catalog["data"].as_array().and_then(|models| {
                            models
                                .iter()
                                .find(|model| model["id"].as_str() == Some(model_id.as_str()))
                        }) {
                            let status = model["status"]["value"].as_str().unwrap_or("unknown");
                            match status {
                                "loaded" | "sleeping" => return Ok(()),
                                "failed" | "error" => {
                                    return Err(format!(
                                        "Model failed to load: {}",
                                        model["status"]
                                            .to_string()
                                            .chars()
                                            .take(1000)
                                            .collect::<String>()
                                    ))
                                }
                                other => last_status = other.to_string(),
                            }
                        } else {
                            return Err(
                                "Model disappeared from the runner catalog while loading".into()
                            );
                        }
                    }
                }
                Ok(response) => last_status = format!("router HTTP {}", response.status()),
                Err(error) => last_status = error.to_string(),
            }
            tokio::time::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(500)),
            )
            .await;
        }
    }
    Ok(())
}
#[tauri::command]
async fn search_models(state: State<'_, CoreState>, query: String) -> Result<Value, String> {
    downloads::search(&state.client, &query).await
}
#[tauri::command]
async fn list_repository_files(state: State<'_, CoreState>, repo: String) -> Result<Value, String> {
    Ok(downloads::repository(&state.client, &repo, None).await?["files"].clone())
}
#[tauri::command]
async fn start_download(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<DownloadJob, String> {
    let directory = state.settings_snapshot()?.download_directory;
    if directory.is_empty() {
        return Err("Choose a download folder in Settings first".into());
    }
    downloads::start(
        state.downloads.clone(),
        state.client.clone(),
        PathBuf::from(directory),
        repo,
        file,
        revision,
    )
    .await
}
#[tauri::command]
fn cancel_download(state: State<CoreState>, id: String) -> Result<(), String> {
    let c = state
        .downloads
        .cancellations
        .lock()
        .map_err(|_| "Download state unavailable")?;
    let flag = c.get(&id).ok_or("Download is not running")?;
    flag.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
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
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--autostart"])
                .build(),
        )
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            let resources = app.path().resource_dir()?;
            let state = CoreState::new(data, resources).map_err(std::io::Error::other)?;
            let settings = state.settings_snapshot().map_err(std::io::Error::other)?;
            let _ = state.scan();
            if settings.runner_autostart {
                if let Err(e) = state.start_runner() {
                    state.log("error", e);
                }
            }
            app.manage(state);
            let show =
                tauri::menu::MenuItem::with_id(app, "show", "Open Llama Deck", true, None::<&str>)?;
            let quit =
                tauri::menu::MenuItem::with_id(app, "quit", "Quit Llama Deck", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&show, &quit])?;
            let mut tray = tauri::tray::TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("Llama Deck")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => {
                        let _ = app.state::<CoreState>().stop_runner();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        tauri::tray::TrayIconEvent::Click {
                            button: tauri::tray::MouseButton::Left,
                            button_state: tauri::tray::MouseButtonState::Up,
                            ..
                        }
                    ) {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let tray_ok = match tray.build(app) {
                Ok(_) => true,
                Err(e) => {
                    app.state::<CoreState>().log(
                        "warning",
                        format!("Tray unavailable; window will remain visible: {e}"),
                    );
                    false
                }
            };
            app.state::<CoreState>()
                .tray_available
                .store(tray_ok, std::sync::atomic::Ordering::Relaxed);
            let login = std::env::args().any(|a| a == "--autostart");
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
                    let _ = state.stop_runner();
                    app.exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_snapshot,
            scan_models,
            choose_directories,
            start_runner,
            stop_runner,
            model_action,
            search_models,
            list_repository_files,
            start_download,
            cancel_download
        ]);
    let app = builder
        .build(tauri::generate_context!())
        .expect("Could not start Llama Deck");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            let _ = app.state::<CoreState>().stop_runner();
        }
    });
}
