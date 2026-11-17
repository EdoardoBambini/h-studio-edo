//! Opt-in real binary test. Never changes systemd, startup entries or user data.
#![cfg(unix)]
use h_studio_lib::{
    service,
    settings::{self, ModelProfile, Settings},
    CoreState,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            unsafe {
                libc::kill(self.0.id() as i32, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if self.0.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
fn spawn_headless(data: &Path, resources: &Path, log_name: &str) -> Process {
    let log = fs::File::create(data.join(log_name)).unwrap();
    Process(
        Command::new(env!("CARGO_BIN_EXE_h-studio"))
            .arg("--headless")
            .arg("--data-dir")
            .arg(data)
            .arg("--resources")
            .arg(resources)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap(),
    )
}
async fn control_ready(process: &mut Process, data: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !service::daemon_available(data) {
        assert!(
            process.0.try_wait().unwrap().is_none(),
            "Headless process exited"
        );
        assert!(Instant::now() < deadline, "Private IPC did not start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
async fn exited(process: &mut Process) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = process.0.try_wait().unwrap() {
            assert!(status.success(), "Headless shutdown failed: {status}");
            return;
        }
        assert!(Instant::now() < deadline, "Headless shutdown timed out");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
async fn control<T: serde::de::DeserializeOwned>(data: &Path, method: &str, params: Value) -> T {
    service::forward(data, method, params)
        .await
        .expect("Headless control socket missing")
        .unwrap()
}
async fn ready(client: &reqwest::Client, base: &str, data: &Path) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let health = client
            .get(format!("{base}/health"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .map(|response| response.status().as_u16())
            .map_err(|error| error.to_string());
        let status = tokio::time::timeout(
            Duration::from_secs(3),
            control::<Value>(data, "get_runner_status", json!({})),
        ).await.unwrap_or_else(|_| json!({"error":"Control status timed out"}));
        // The gateway can listen before start_runner has committed the owned
        // runtime and cleared its transition. HTTP health alone is not the
        // readiness contract exposed to the desktop/tray control channel.
        if health.as_ref().is_ok_and(|code| (200..300).contains(code))
            && status["active"] == true
            && status["phase"] == "ready"
        {
            return status;
        }
        if Instant::now() > deadline {
            let snapshot = tokio::time::timeout(
                Duration::from_secs(3),
                control::<Value>(data, "get_snapshot", json!({})),
            ).await.unwrap_or_else(|_| json!({"error":"Snapshot timed out"}));
            panic!("Headless runner did not become ready: health={health:?}, control={status}, snapshot={snapshot}");
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}
async fn infer(client: &reqwest::Client, base: &str, alias: &str) -> Value {
    let response=client.post(format!("{base}/v1/chat/completions")).json(&json!({"model":alias,"messages":[{"role":"user","content":"Say hello."}],"max_tokens":8,"temperature":0,"stream":false})).timeout(Duration::from_secs(120)).send().await.unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert!(
        status.is_success(),
        "Inference {alias} HTTP {status}: {body}"
    );
    assert!(
        body["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0,
        "{body}"
    );
    body
}

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn headless_binary_controls_its_runner_and_swaps_api_profiles_without_a_display() {
    let model = PathBuf::from(
        std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL is required"),
    )
    .canonicalize()
    .unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"))
        .canonicalize()
        .unwrap();
    let data = PathBuf::from("/tmp").join(format!("ld-headless-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&data).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let configuration = Settings {
        api_port: port,
        context_size: 2048,
        // This test exercises single-resident eviction; the separate model
        // control test covers the new multi-resident default.
        max_loaded_models: 1,
        gpu_layers: "0".into(),
        // This fixture exercises ownership/restart semantics. Dedicated real
        // profile tests cover RAM admission under the host's current pressure.
        memory_protection_mode: settings::MemoryProtectionMode::Off,
        download_directory: data.join("downloads").to_string_lossy().into(),
        model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
        model_profiles: vec![
            ModelProfile {
                id: "smoke-a".into(),
                api_alias: "smoke-a".into(),
                name: "First profile".into(),
                model_path: model.to_string_lossy().into(),
                context_size: Some(2048),
                ..ModelProfile::default()
            },
            ModelProfile {
                id: "smoke-b".into(),
                api_alias: "smoke-b".into(),
                name: "Second profile".into(),
                model_path: model.to_string_lossy().into(),
                context_size: Some(4096),
                ..ModelProfile::default()
            },
        ],
        runner_before_login: true,
        ..Settings::default()
    };
    settings::save(&data.join("settings.json"), &configuration).unwrap();
    let mut process = spawn_headless(&data, &resources, "headless.log");
    control_ready(&mut process, &data).await;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let tray_status = ready(&client, &base, &data).await;
    assert_eq!(tray_status["active"], true);
    assert_eq!(tray_status["phase"], "ready");
    let saved: Settings = control(&data, "get_settings", json!({})).await;
    assert_eq!(saved.model_profiles.len(), 2);
    let devices: Value = control(&data, "runtime_devices", json!({})).await;
    assert!(devices["devices"].as_array().unwrap().iter().all(|device| {
        device["id"].as_str().is_some_and(|id| !id.is_empty())
            && device["name"].as_str().is_some_and(|name| !name.is_empty())
    }));
    let after_detection: Settings = control(&data, "get_settings", json!({})).await;
    assert_eq!(after_detection.device, saved.device);
    assert_eq!(after_detection.gpu_layers, saved.gpu_layers);
    let scanned: Value = control(&data, "scan_models", json!({})).await;
    assert!(scanned
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["path"] == model.to_string_lossy().as_ref()));
    let snapshot: Value = control(&data, "get_snapshot", json!({})).await;
    let desktop = CoreState::new(data.clone(), resources.clone()).unwrap();
    service::start(desktop.clone()).await.unwrap();
    let started_again: Value = control(&data, "get_snapshot", json!({})).await;
    assert_eq!(started_again["runner"]["pid"], snapshot["runner"]["pid"]);
    assert_eq!(snapshot["models"].as_array().unwrap().len(), 2);
    assert!(
        snapshot["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["state"] == "unloaded"),
        "The model catalog must not preload weights: {snapshot}"
    );
    let first = infer(&client, &base, "smoke-a").await;
    let loaded_status: Value = control(&data, "get_runner_status", json!({})).await;
    assert_eq!(loaded_status["phase"], "loaded");
    let second = infer(&client, &base, "smoke-b").await;
    let switched: Value = control(&data, "get_snapshot", json!({})).await;
    let profiles = switched["models"].as_array().unwrap();
    assert_eq!(
        profiles
            .iter()
            .find(|entry| entry["id"] == "smoke-a")
            .unwrap()["state"],
        "unloaded"
    );
    let active = profiles
        .iter()
        .find(|entry| entry["id"] == "smoke-b")
        .unwrap();
    assert_eq!(active["state"], "loaded");
    assert_eq!(active["contextSize"], 4096);
    let router_pid = switched["runner"]["pid"].as_u64().unwrap();
    // Unexpected router loss is recovered while desired=true, without another GUI.
    assert_eq!(
        unsafe { libc::kill(-(router_pid as i32), libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let current: Value = control(&data, "get_snapshot", json!({})).await;
        if current["runner"]["state"] == "ready"
            && current["runner"]["pid"].as_u64() != Some(router_pid)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Watchdog did not recover: {current}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // Boot mode Stop releases inference while retaining its single chat/control owner.
    let original_process = process.0.id();
    let persisted = fs::read(data.join("settings.json")).unwrap();
    service::stop(desktop.clone()).await.unwrap();
    assert!(process.0.try_wait().unwrap().is_none());
    assert!(service::daemon_available(&data));
    let stopped: Value = control(&data, "get_runner_status", json!({})).await;
    assert_eq!(stopped["active"], false);
    assert_eq!(stopped["phase"], "stopped");
    // A complete supervisor interval must not respawn a deliberately stopped engine.
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let stopped: Value = control(&data, "get_snapshot", json!({})).await;
    assert_eq!(stopped["runner"]["active"], false);
    assert_eq!(fs::read(data.join("settings.json")).unwrap(), persisted);
    let free = std::net::TcpListener::bind(("127.0.0.1", port))
        .expect("Stop left the inference API occupied");
    drop(free);
    // Start resumes inference on that same owner; it never creates a second store.
    service::start(desktop).await.unwrap();
    ready(&client, &base, &data).await;
    let resumed = infer(&client, &base, "smoke-a").await;
    let ping: Value = control(&data, "ping", json!({})).await;
    assert_eq!(ping["pid"], original_process);
    // Only explicit owner shutdown (update/disable/uninstall) closes the control process.
    let _: Value = control(&data, "shutdown_owner", json!({})).await;
    exited(&mut process).await;
    assert!(!data.join("service/control.sock").exists());
    assert!(!service::daemon_available(&data));
    // A later whole-service start creates a new owner, with the same profiles.
    let mut process = spawn_headless(&data, &resources, "headless-restarted.log");
    assert_ne!(process.0.id(), original_process);
    control_ready(&mut process, &data).await;
    ready(&client, &base, &data).await;
    let third = infer(&client, &base, "smoke-a").await;
    assert_eq!(
        unsafe { libc::kill(process.0.id() as i32, libc::SIGTERM) },
        0
    );
    exited(&mut process).await;
    assert!(!data.join("service/control.sock").exists());
    assert!(!service::daemon_available(&data));
    let _free = std::net::TcpListener::bind(("127.0.0.1", port))
        .expect("Headless shutdown left the API port occupied");
    let artifacts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    fs::write(artifacts.join("headless-smoke.json"),serde_json::to_vec_pretty(&json!({"passed":true,"noDisplay":true,"twoProfiles":true,"loadedByRequestsOnly":true,"profileSwap":true,"contextOverride":4096,"beforeLoginStopPreservesOwner":true,"explicitShutdownExitsService":true,"inferenceRestartReusesOwner":true,"restartCreatesNewOwner":true,"watchdogRecoversRouter":true,"completionTokens":[first["usage"]["completion_tokens"],second["usage"]["completion_tokens"],resumed["usage"]["completion_tokens"],third["usage"]["completion_tokens"]]})).unwrap()).unwrap();
    drop(process);
    let _ = fs::remove_dir_all(data);
}
