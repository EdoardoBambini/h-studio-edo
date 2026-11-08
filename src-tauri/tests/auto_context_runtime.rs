//! Opt-in integration proof for Auto policy, actual public metadata and stable
//! cached memory planning. All settings and runtime processes are isolated.
use h_studio_lib::{
    settings::{ModelProfile, Settings, AUTO_CONTEXT},
    CoreState,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture {
    state: CoreState,
    data: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.state.stop_runner();
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn auto_context_reports_actual_allocation_and_catalog_edits_preserve_fit_plan() {
    let model = PathBuf::from(
        std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL is required"),
    )
    .canonicalize()
    .unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let data = std::env::temp_dir().join(format!("hstudio-auto-context-{}", uuid::Uuid::new_v4()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let device = std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_else(|_| "none".into());
    let configuration = Settings {
        api_port: port,
        context_size: AUTO_CONTEXT,
        gpu_layers: std::env::var("H_STUDIO_TEST_GPU_LAYERS").unwrap_or_else(|_| "auto".into()),
        device: device.clone(),
        max_loaded_models: std::env::var("H_STUDIO_TEST_MAX_MODELS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1),
        model_idle_timeout_seconds: 0,
        download_directory: data.join("downloads").to_string_lossy().into(),
        model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
        model_profiles: vec![
            ModelProfile {
                id: "auto".into(),
                api_alias: "auto".into(),
                model_path: model.to_string_lossy().into(),
                ..Default::default()
            },
            ModelProfile {
                id: "fixed".into(),
                api_alias: "fixed".into(),
                model_path: model.to_string_lossy().into(),
                context_size: Some(512),
                gpu_layers: Some("all".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    h_studio_lib::settings::save(&data.join("settings.json"), &configuration).unwrap();
    let fixture = Fixture {
        state: CoreState::new(data.clone(), resources).unwrap(),
        data,
    };
    fixture.state.scan().unwrap();
    fixture.state.start_runner().unwrap();
    let base = fixture.state.endpoint().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if fixture
            .state
            .client
            .get(format!("{base}/health"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
        {
            break;
        }
        assert!(Instant::now() < deadline, "Provider did not become ready");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let preset_before = std::fs::read_to_string(fixture.data.join("models.ini")).unwrap();
    assert!(preset_before.contains("[auto]\n"));
    assert!(preset_before.contains("fit-ctx = 4096"));
    let cpu_placement = configuration.gpu_layers == "0";
    if cpu_placement {
        let section = preset_before
            .split("[auto]\n")
            .nth(1)
            .unwrap()
            .split("\n[")
            .next()
            .unwrap();
        assert!(section.lines().any(|line| line == "device = none"));
    }
    if device == "none" || device.starts_with("MTL") || cpu_placement {
        let section = preset_before
            .split("[auto]\n")
            .nth(1)
            .unwrap()
            .split("\n[")
            .next()
            .unwrap();
        assert!(
            section.contains("fit-target = "),
            "Auto allocation must use the cached CPU/unified budget: {section}"
        );
    }
    let initial: Value = fixture
        .state
        .client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let initial_auto = initial["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "auto")
        .unwrap();
    assert!(
        initial_auto.get("context_length").is_none(),
        "An unloaded Auto profile must not advertise a fabricated allocation: {initial_auto}"
    );
    for (alias, expected) in [("auto", None), ("fixed", Some(512))] {
        let response=fixture.state.client.post(format!("{base}/v1/chat/completions"))
            .json(&json!({"model":alias,"messages":[{"role":"user","content":"Hello"}],"max_tokens":2,"temperature":0,"stream":false}))
            .timeout(Duration::from_secs(120)).send().await.unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        if !status.is_success() {
            if let Ok(snapshot) = fixture.state.snapshot().await {
                eprintln!("Failure snapshot runner: {}", snapshot["runner"]);
                if let Some(logs) = snapshot["logs"].as_array() {
                    for log in logs.iter().rev().take(32).rev() {
                        eprintln!("{} {}", log["level"], log["message"]);
                    }
                }
            }
        }
        assert!(status.is_success(), "{alias} returned {status}: {body}");
        assert!(
            body["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0,
            "{body}"
        );
        let catalog: Value = fixture
            .state
            .client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let entry = catalog["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == alias)
            .unwrap();
        let actual = entry["context_length"]
            .as_u64()
            .expect("Loaded profile must publish its actual allocation");
        assert!(
            actual >= 512,
            "Auto sentinel must never become a token budget: {entry}"
        );
        if let Some(expected) = expected {
            assert_eq!(actual, expected, "Explicit context must remain fixed");
        }
        eprintln!(
            "CoreState {device}/{alias}: actual context {actual}, usage {}",
            body["usage"]
        );
    }
    let mut renamed = fixture.state.settings_snapshot().unwrap();
    renamed.model_profiles[0].name = "Renamed Auto".into();
    fixture.state.persist_settings(renamed).unwrap();
    assert_eq!(
        std::fs::read_to_string(fixture.data.join("models.ini")).unwrap(),
        preset_before,
        "A display-name edit must not resample RAM or alter any native preset"
    );
    if device == "none" || device.starts_with("MTL") || cpu_placement {
        let mut limited = fixture.state.settings_snapshot().unwrap();
        limited.runner_memory_limit_mib = 4096;
        fixture.state.persist_settings(limited).unwrap();
        let next = std::fs::read_to_string(fixture.data.join("models.ini")).unwrap();
        // A smaller process budget cannot give Auto more room. It need not
        // change the native preset when startup RAM headroom was already the
        // tighter constraint (common while development tools are open).
        let margin = |ini: &str| -> u64 {
            ini.split("[auto]\n")
                .nth(1)
                .unwrap()
                .lines()
                .find_map(|line| line.strip_prefix("fit-target = "))
                .unwrap()
                .parse()
                .unwrap()
        };
        assert!(margin(&next) >= margin(&preset_before));
        assert_eq!(
            fixture
                .state
                .settings_snapshot()
                .unwrap()
                .runner_memory_limit_mib,
            4096
        );
        let fixed_before = preset_before
            .split("[fixed]\n")
            .nth(1)
            .unwrap()
            .split("\n[")
            .next()
            .unwrap();
        let fixed_after = next
            .split("[fixed]\n")
            .nth(1)
            .unwrap()
            .split("\n[")
            .next()
            .unwrap();
        assert_eq!(
            fixed_after, fixed_before,
            "A memory budget edit must not alter a fully fixed profile"
        );
        assert!(fixture.state.is_runner_running());
    }
}
