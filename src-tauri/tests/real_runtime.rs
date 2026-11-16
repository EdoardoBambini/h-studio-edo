//! Explicit opt-in end-to-end test. Uses the *bundled* engine and a pinned tiny model.
//! Does not modify the user's settings, startup entries, models, or existing runner.
//! GPU opt-in: H_STUDIO_TEST_GPU_LAYERS=all H_STUDIO_TEST_DEVICE=<runtime ID>
//! and LLAMA_ARG_LOG_VERBOSITY=4, so the offload assertion can inspect engine logs.
use h_studio_lib::CoreState;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn idle_sleep_waits_for_nonstreaming_work_and_dashboard_does_not_keep_it_awake() {
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
        .canonicalize()
        .unwrap();
    let data = std::env::temp_dir().join(format!("ld-idle-{}", uuid::Uuid::new_v4()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let configuration = h_studio_lib::settings::Settings {
        api_port: port,
        context_size: 4096,
        model_idle_timeout_seconds: 1,
        // This tiny fixture isolates idle/nonstreaming semantics. Dedicated
        // native policy tests cover RAM admission under real host pressure.
        memory_protection_mode: h_studio_lib::settings::MemoryProtectionMode::Off,
        gpu_layers: "0".into(),
        download_directory: data.join("downloads").to_string_lossy().into(),
        model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
        model_profiles: vec![h_studio_lib::settings::ModelProfile {
            id: "fixture".into(), api_alias: "fixture".into(),
            model_path: model.to_string_lossy().into_owned(), ..Default::default()
        }],
        ..Default::default()
    };
    h_studio_lib::settings::save(&data.join("settings.json"), &configuration).unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(data.clone(), resources).unwrap();
    let models = state.scan().unwrap();
    assert!(models.iter().any(|model_entry| model_entry.path == model.to_string_lossy()));
    let id = "fixture".to_owned();
    state.start_runner().unwrap();
    let base = state.endpoint().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !state
        .client
        .get(format!("{base}/health"))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
    {
        assert!(Instant::now() < deadline, "Router never became ready");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let client = state.client.clone();
    let request_url = format!("{base}/v1/chat/completions");
    let request_id = id.clone();
    let inference = tokio::spawn(async move {
        // Exercise real nonstreaming work past the one-second idle threshold,
        // without making duration depend on hosted CPU throughput. The pinned
        // runtime's generation-time budget stops only at a newline, so the
        // grammar guarantees frequent safe stopping points.
        client.post(request_url).json(&json!({
            "model":request_id,
            "messages":[{"role":"user","content":"Write x on each line."}],
            "grammar":"root ::= (\"x\\n\")+",
            "max_tokens":3072,
            "t_max_predict_ms":3000,
            "ignore_eos":true,
            "temperature":0,
            "stream":false
        }))
            .timeout(Duration::from_secs(120)).send().await.unwrap()
    });
    let mut active_since = None;
    let mut observed_active_past_timeout = false;
    while !inference.is_finished() {
        let snapshot = state.snapshot().await.unwrap();
        if snapshot["metrics"]["requestsProcessing"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0
        {
            let since = active_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_millis(1200) {
                observed_active_past_timeout = true;
                let props: Value = state
                    .client
                    .get(format!("{base}/props"))
                    .query(&[("model", id.as_str()), ("autoload", "false")])
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                assert_eq!(
                    props["is_sleeping"], false,
                    "Active nonstreaming inference must never sleep"
                );
            }
        }
        assert!(
            Instant::now() < deadline + Duration::from_secs(120),
            "Inference did not complete"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let response = inference.await.unwrap();
    let status = response.status();
    let output: Value = response.json().await.unwrap();
    assert!(status.is_success(), "{status}: {output}");
    assert!(output["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0);
    eprintln!("Idle fixture completed real nonstreaming generation: {}", output["usage"]);
    assert!(
        observed_active_past_timeout,
        "The CPU fixture must exercise work longer than the one-second idle timeout"
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        // Keep the dashboard open: passive metrics/props polling must not reset
        // the idle timer or wake the sleeping model through a slots request.
        let _ = state.snapshot().await.unwrap();
        let props: Value = state
            .client
            .get(format!("{base}/props"))
            .query(&[("model", id.as_str()), ("autoload", "false")])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if props["is_sleeping"] == true {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Model did not sleep with the dashboard polling: {props}"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert!(
        state.is_runner_running(),
        "Sleeping a model must not stop its API runner"
    );
    let response = state.client.post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":id,"messages":[{"role":"user","content":"Hello"}],"max_tokens":4,"stream":false}))
        .timeout(Duration::from_secs(60)).send().await.unwrap();
    assert!(
        response.status().is_success(),
        "Sleeping model failed to reload"
    );
    let resumed: Value = response.json().await.unwrap();
    assert!(resumed["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0);
    state.stop_runner().unwrap();
    drop(state);
    std::fs::remove_dir_all(data).unwrap();
}

#[tokio::test]
#[ignore = "Run scripts/fetch-smoke-model.mjs, then set H_STUDIO_TEST_MODEL"]
async fn bundled_runner_serves_and_stops_without_external_setup() {
    let model = PathBuf::from(
        std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL is required"),
    )
    .canonicalize()
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let data = std::env::temp_dir().join(format!("h-studio-real-{}", uuid::Uuid::new_v4()));
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(data.clone(), resources).unwrap();
    {
        let mut settings = state.settings.lock().unwrap();
        settings.api_port = port;
        settings.context_size = 2048;
        // CPU remains the portable default; explicit opt-in also exercises the
        // actual selected GPU, rather than treating enumeration as a load test.
        settings.gpu_layers = std::env::var("H_STUDIO_TEST_GPU_LAYERS").unwrap_or_else(|_| "0".into());
        settings.device = std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_default();
        settings.model_directories = vec![model.parent().unwrap().to_string_lossy().to_string()];
        settings.download_directory = data.join("downloads").to_string_lossy().into_owned();
        settings.model_profiles = vec![h_studio_lib::settings::ModelProfile {
            id: "fixture".into(), api_alias: "fixture".into(),
            model_path: model.to_string_lossy().into_owned(), ..Default::default()
        }];
        settings.runner_path.clear(); // This test MUST resolve the engine bundled with the app.
    }
    let models = state.scan().unwrap();
    let selected = models
        .iter()
        .find(|m| m.path == model.to_string_lossy())
        .expect("Scanned test model missing");
    assert!(
        selected.error.is_none(),
        "GGUF parser rejected model: {:?}",
        selected.error
    );
    let id = "fixture".to_owned();
    state.start_runner().unwrap();
    let base = state.endpoint().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if state
            .client
            .get(format!("{base}/health"))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            break;
        }
        if Instant::now() > deadline {
            panic!(
                "Bundled engine did not start: {}",
                state.snapshot().await.unwrap()
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let catalog: Value = state.client.get(format!("{base}/v1/models"))
        .send().await.unwrap().json().await.unwrap();
    let advertised = catalog["data"].as_array().unwrap().iter().find(|entry| entry["id"] == id).unwrap();
    assert_eq!(advertised["context_length"], 2048);
    assert_eq!(advertised["h_studio"]["schema_version"], 1);
    assert!(!catalog.to_string().contains(model.to_str().unwrap()));
    let sleeping: Value = state.client.get(format!("{base}/models")).send().await.unwrap().json().await.unwrap();
    assert!(sleeping["data"].as_array().unwrap().iter().all(|entry| entry["h_studio"]["runtime"]["state"] == "unloaded"), "Reading metadata loaded a model or omitted its declared runtime state: {sleeping}");
    let started = Instant::now();
    let response = state.client.post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":id,"messages":[{"role":"user","content":"Say hello in a short sentence."}],"max_tokens":32,"temperature":0,"stream":false}))
        .timeout(Duration::from_secs(120)).send().await.unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert!(status.is_success(), "Inference HTTP {status}: {body}; snapshot: {}", state.snapshot().await.unwrap());
    assert!(
        !body["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .is_empty(),
        "No generated text: {body}"
    );
    assert!(body["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0);
    let snapshot = state.snapshot().await.unwrap();
    if std::env::var("H_STUDIO_TEST_GPU_LAYERS").is_ok_and(|layers| layers != "0") {
        assert!(snapshot["logs"].as_array().into_iter().flatten().filter_map(|entry| entry["message"].as_str()).any(|message| {
            message.split_once("offloaded ").and_then(|(_, tail)| tail.split_once('/')).and_then(|(count, _)| count.parse::<u32>().ok()).is_some_and(|count| count > 0)
        }), "GPU smoke did not confirm any offloaded layers: {}", snapshot["logs"]);
    }
    let current = snapshot["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap();
    assert_eq!(
        current["contextSize"], 2048,
        "Harness context must match allocation, not the GGUF training maximum"
    );
    assert_eq!(snapshot["runner"]["state"], "ready");
    assert!(
        snapshot["metrics"]["totalGeneratedTokens"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0,
        "Real metrics were not parsed: {}",
        snapshot["metrics"]
    );
    let cross_origin = state
        .client
        .get(format!("{base}/v1/models"))
        .header("Origin", "https://unrelated.example")
        .send()
        .await
        .unwrap();
    assert_ne!(
        cross_origin
            .headers()
            .get("access-control-allow-origin")
            .and_then(|h| h.to_str().ok()),
        Some("*")
    );
    let report = json!({"passed":true,"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"runtime_override":false,"api_context":2048,"completion_tokens":body["usage"]["completion_tokens"],"generated_text":body["choices"][0]["message"]["content"],"seconds":started.elapsed().as_secs_f64(),"snapshot":snapshot});
    state.stop_runner().unwrap();
    assert!(state.endpoint().is_err());
    let _port_free = std::net::TcpListener::bind(("127.0.0.1", port))
        .expect("Runner left its API port occupied after stop");
    let artifacts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    std::fs::write(
        artifacts.join("native-smoke.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    drop(state);
    let _ = std::fs::remove_dir_all(data);
}
