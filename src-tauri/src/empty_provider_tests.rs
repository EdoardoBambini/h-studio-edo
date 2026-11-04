//! Real engine coverage without rebuilding or replacing the desktop executable.
use crate::{settings, CoreState};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn empty_provider_transitions_to_first_profile_without_loading_until_requested() {
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
        .canonicalize()
        .unwrap();
    let data =
        std::env::temp_dir().join(format!("hstudio-empty-transition-{}", uuid::Uuid::new_v4()));
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(data.clone(), resources).unwrap();
    let mut configuration = state.settings_snapshot().unwrap();
    configuration.api_port = port;
    configuration.context_size = 4096;
    configuration.gpu_layers = "0".into();
    state.persist_settings(configuration.clone()).unwrap();
    state.start_runner().unwrap();
    let base = state.endpoint().unwrap();
    configuration.memory_protection_enabled = false;
    configuration.memory_reserve_mib = 1048576;
    configuration.vram_reserve_mib = 1048576;
    configuration.model_profiles.push(settings::ModelProfile {
        id: "first".into(),
        api_alias: "first".into(),
        model_path: model.to_string_lossy().into(),
        ..Default::default()
    });
    state.persist_settings(configuration.clone()).unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(reply) = state.client.get(format!("{base}/models")).send().await {
                if let Ok(value) = reply.json::<Value>().await {
                    if value["data"][0]["status"]["value"] == "unloaded" {
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("First profile must be published without loading its weights");
    let response=state.client.post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":"first","messages":[{"role":"user","content":"Say hello."}],"max_tokens":8,"stream":false}))
        .send().await.unwrap();
    assert!(
        response.status().is_success(),
        "{}",
        response.text().await.unwrap()
    );
    configuration.model_profiles[0].enabled = false;
    state.persist_settings(configuration).unwrap();
    let models: Value = state
        .client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["data"], json!([]));
    assert!(state.is_runner_running());
    assert!(
        state.runner.lock().unwrap().child.is_none(),
        "The last exposure releases the engine and keeps the empty API online"
    );
    state.stop_runner().unwrap();
    drop(state);
    std::fs::remove_dir_all(data).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn online_core_updates_thresholds_and_deletes_an_idle_mapped_model_without_losing_its_api() {
    let fixture = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
        .canonicalize()
        .unwrap();
    let root = std::env::temp_dir().join(format!("hstudio-online-core-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("models")).unwrap();
    let root = root.canonicalize().unwrap();
    let model = root.join("models/model.gguf");
    std::fs::copy(&fixture, &model).unwrap();
    let keep = root.join("models/keep.gguf");
    let mut header = b"GGUF".to_vec();
    header.extend(3u32.to_le_bytes());
    header.extend(0u64.to_le_bytes());
    header.extend(0u64.to_le_bytes());
    std::fs::write(&keep, header).unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let mut state = CoreState::new(root.join("data"), resources).unwrap();
    state.downloads =
        std::sync::Arc::new(crate::downloads::Downloads::load(&state.data_dir).unwrap());
    let mut settings = state.settings_snapshot().unwrap();
    settings.api_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    settings.context_size = 2048;
    settings.gpu_layers = "0".into();
    settings.model_directories = vec![root.join("models").to_string_lossy().into()];
    settings.download_directory = settings.model_directories[0].clone();
    state.persist_settings(settings.clone()).unwrap();
    state.start_runner().unwrap();
    let endpoint = state.endpoint().unwrap();
    settings.model_profiles.push(settings::ModelProfile {
        id: "live".into(),
        api_alias: "live".into(),
        model_path: model.to_string_lossy().into(),
        ..Default::default()
    });
    state.persist_settings(settings.clone()).unwrap();
    let pid = state.runner.lock().unwrap().child.as_ref().unwrap().id();
    let answer = state
        .client
        .post(format!("{endpoint}/v1/chat/completions"))
        .json(
            &json!({"model":"live","messages":[{"role":"user","content":"Hello"}],"max_tokens":8}),
        )
        .send()
        .await
        .unwrap();
    assert!(
        answer.status().is_success(),
        "{}",
        answer.text().await.unwrap()
    );
    answer.bytes().await.unwrap();
    tokio::time::sleep(Duration::from_millis(350)).await;
    // The same process and monitor apply safe memory changes while loaded.
    settings.memory_reserve_mib = 512;
    settings.runner_memory_limit_mib = 8192;
    settings.runner_vram_limit_mib = 16384;
    state.persist_settings(settings.clone()).unwrap();
    assert_eq!(
        state.runner.lock().unwrap().child.as_ref().unwrap().id(),
        pid
    );
    let models: Value = state
        .client
        .get(format!("{endpoint}/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["data"][0]["status"]["value"], "loaded");
    // Disabling is a real hot policy update, not just a desktop UI flag.
    let mut disabled = settings.clone();
    disabled.memory_protection_enabled = false;
    disabled.memory_reserve_mib = 1048576;
    disabled.vram_reserve_mib = 1048576;
    state.persist_settings(disabled.clone()).unwrap();
    assert!(!state.settings_snapshot().unwrap().memory_protection_enabled);
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(state.is_runner_running());
    state.persist_settings(settings.clone()).unwrap();
    assert!(state.settings_snapshot().unwrap().memory_protection_enabled);
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    let before = state.settings_snapshot().unwrap();
    let mut impossible = before.clone();
    impossible.memory_reserve_mib = 1048576;
    assert!(state.persist_settings(impossible).is_err());
    assert_eq!(state.settings_snapshot().unwrap(), before);
    assert_eq!(
        crate::settings::load(&state.data_dir.join("settings.json")).unwrap(),
        before
    );
    assert_eq!(
        state.runner.lock().unwrap().child.as_ref().unwrap().id(),
        pid
    );
    // Disabled draft references are removed together with a mapped primary.
    settings.model_profiles.push(settings::ModelProfile {
        id: "draft-user".into(),
        api_alias: "draft-user".into(),
        model_path: keep.to_string_lossy().into(),
        enabled: false,
        draft: Some(settings::DraftProfile {
            model_path: model.to_string_lossy().into(),
            ..Default::default()
        }),
        ..Default::default()
    });
    state.persist_settings(settings.clone()).unwrap();
    let scanned = state
        .scan()
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == model.to_string_lossy())
        .unwrap();
    let delete_state = state.clone();
    tokio::task::spawn_blocking(move || {
        delete_state.delete_model(&scanned.id, scanned.size_bytes, scanned.modified_at)
    })
    .await
    .unwrap()
    .unwrap();
    assert!(!model.exists());
    assert!(keep.is_file());
    assert!(fixture.is_file());
    assert!(state.settings_snapshot().unwrap().model_profiles.is_empty());
    assert!(state.is_runner_running());
    assert!(state.runner.lock().unwrap().child.is_none());
    let response = state
        .client
        .get(format!("{endpoint}/health"))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let models: Value = state
        .client
        .get(format!("{endpoint}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["data"], json!([]));
    state.stop_runner().unwrap();
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}
