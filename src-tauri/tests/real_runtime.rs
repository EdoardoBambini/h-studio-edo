//! Explicit opt-in end-to-end test. Uses the *bundled* engine and a pinned tiny model.
//! Does not modify the user's settings, startup entries, models, or existing runner.
use llama_deck_lib::CoreState;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[tokio::test]
#[ignore = "Run scripts/fetch-smoke-model.mjs, then set LLAMA_DECK_TEST_MODEL"]
async fn bundled_runner_serves_and_stops_without_external_setup() {
    let model = PathBuf::from(
        std::env::var_os("LLAMA_DECK_TEST_MODEL").expect("LLAMA_DECK_TEST_MODEL is required"),
    )
    .canonicalize()
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let data = std::env::temp_dir().join(format!("llama-deck-real-{}", uuid::Uuid::new_v4()));
    let resources = std::env::var_os("LLAMA_DECK_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(data.clone(), resources).unwrap();
    {
        let mut settings = state.settings.lock().unwrap();
        settings.api_port = port;
        settings.context_size = 2048;
        settings.gpu_layers = "0".into(); // CI hosts need no GPU. Desktop Metal/Vulkan availability is separate.
        settings.model_directories = vec![model.parent().unwrap().to_string_lossy().to_string()];
        settings.exposed_model_paths = vec![model.to_string_lossy().to_string()];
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
    let id = selected.id.clone();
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
    let started = Instant::now();
    let response = state.client.post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":id,"messages":[{"role":"user","content":"Say hello in a short sentence."}],"max_tokens":32,"temperature":0,"stream":false}))
        .timeout(Duration::from_secs(120)).send().await.unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert!(status.is_success(), "Inference HTTP {status}: {body}");
    assert!(
        !body["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .is_empty(),
        "No generated text: {body}"
    );
    assert!(body["usage"]["completion_tokens"].as_u64().unwrap_or(0) > 0);
    let snapshot = state.snapshot().await.unwrap();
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
