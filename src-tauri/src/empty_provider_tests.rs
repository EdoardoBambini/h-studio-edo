//! Real engine coverage without rebuilding or replacing the desktop executable.
use crate::{settings, CoreState};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn memory_protection_profiles_apply_to_a_live_provider_and_real_generation() {
    use settings::MemoryProtectionMode;
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL"))
        .canonicalize().unwrap();
    let data = std::env::temp_dir().join(format!("hstudio-memory-profile-native-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(data.join("models")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let mut configuration = settings::Settings {
        api_port:port, device:std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_else(|_| "none".into()),
        context_size:settings::AUTO_CONTEXT, gpu_layers:"auto".into(),
        model_directories:vec![data.join("models").to_string_lossy().into_owned()], download_directory:data.join("models").to_string_lossy().into_owned(),
        memory_protection_mode:MemoryProtectionMode::Balanced,
        // These are valid stored values but unusable for this machine. A
        // preset must ignore them before starting the engine or fitting models.
        memory_reserve_mib:1_048_576, runner_memory_limit_mib:1_048_576,
        vram_reserve_mib:1_048_576, runner_vram_limit_mib:1_048_576,
        model_profiles:vec![settings::ModelProfile {id:"fixture".into(),api_alias:"fixture".into(),
            model_path:model.to_string_lossy().into_owned(),..Default::default()}],
        ..Default::default()
    };
    settings::save(&data.join("settings.json"), &configuration).unwrap();
    struct Cleanup {core:CoreState, data:PathBuf}
    impl Drop for Cleanup {fn drop(&mut self) {let _=self.core.stop_runner();let _=std::fs::remove_dir_all(&self.data);}}
    let fixture = Cleanup {core:CoreState::new(data.clone(),resources).unwrap(),data};
    fixture.core.start_runner().unwrap();
    let endpoint = fixture.core.endpoint().unwrap();
    let pid = fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id();
    tokio::time::timeout(Duration::from_secs(30),async {
        loop {
            if fixture.core.client.get(format!("{endpoint}/health")).send().await.is_ok_and(|response| response.status().is_success()) {break;}
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    for mode in [MemoryProtectionMode::Balanced,MemoryProtectionMode::Strict,MemoryProtectionMode::Relaxed,
        MemoryProtectionMode::Custom,MemoryProtectionMode::Off,MemoryProtectionMode::Balanced] {
        configuration.memory_protection_mode = mode;
        if mode == MemoryProtectionMode::Custom {
            configuration.memory_reserve_mib = 512;
            configuration.runner_memory_limit_mib = 8192;
            configuration.vram_reserve_mib = 512;
            configuration.runner_vram_limit_mib = 4096;
        } else {
            configuration.memory_reserve_mib = 1_048_576;
            configuration.runner_memory_limit_mib = 1_048_576;
            configuration.vram_reserve_mib = 1_048_576;
            configuration.runner_vram_limit_mib = 1_048_576;
        }
        let before = fixture.core.settings_snapshot().unwrap();
        if let Err(error) = fixture.core.persist_settings(configuration.clone()) {
            // The fixture must respect actual desktop pressure. Strict's
            // reserve may legitimately exceed the RAM available on a busy Mac.
            assert!(error.contains("Not enough available RAM to keep the system reserve"),
                "Unexpected {} profile failure: {error}", mode.as_str());
            assert_eq!(fixture.core.settings_snapshot().unwrap(), before);
            assert_eq!(settings::load(&fixture.core.data_dir.join("settings.json")).unwrap(), before);
            assert_eq!(fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
            eprintln!("Native memory profile {}: expected admission rejection under current RAM pressure; saved settings and provider PID preserved", mode.as_str());
            continue;
        }
        assert_eq!(fixture.core.settings_snapshot().unwrap().memory_protection_mode, mode);
        assert_eq!(settings::load(&fixture.core.data_dir.join("settings.json")).unwrap(), configuration);
        assert_eq!(fixture.core.runner.lock().unwrap().child.as_ref().unwrap().id(), pid,
            "Changing a memory profile must keep the same provider process");
        crate::provider_control::change(fixture.core.clone(),"fixture".into(),true).await.unwrap();
        let response = fixture.core.client.post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":"fixture","messages":[{"role":"user","content":"Say hello in one short sentence."}],"max_tokens":8,"stream":false}))
            .timeout(Duration::from_secs(120)).send().await.unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert!(status.is_success(),"{}: {body}",mode.as_str());
        assert!(body["choices"][0]["message"]["content"].as_str().is_some_and(|text| !text.trim().is_empty()));
        assert!(fixture.core.is_runner_running());
        crate::provider_control::change(fixture.core.clone(),"fixture".into(),false).await.unwrap();
        eprintln!("Native memory profile {}: saved, loaded, generated, unloaded; provider PID preserved",mode.as_str());
    }
}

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
    configuration.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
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
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    settings.memory_reserve_mib = 512;
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
    settings.runner_memory_limit_mib = 8192;
    settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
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
    disabled.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
    disabled.memory_reserve_mib = 1048576;
    disabled.vram_reserve_mib = 1048576;
    state.persist_settings(disabled.clone()).unwrap();
    assert!(!state.settings_snapshot().unwrap().memory_protection_enabled());
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(state.is_runner_running());
    state.persist_settings(settings.clone()).unwrap();
    assert!(state.settings_snapshot().unwrap().memory_protection_enabled());
    assert_eq!(state.runner.lock().unwrap().child.as_ref().unwrap().id(), pid);
    let before = state.settings_snapshot().unwrap();
    let mut impossible = before.clone();
    impossible.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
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
