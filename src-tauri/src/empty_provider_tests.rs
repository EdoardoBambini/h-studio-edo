//! Real engine coverage without rebuilding or replacing the desktop executable.
use crate::{CoreState, settings};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn empty_provider_transitions_to_first_profile_without_loading_until_requested() {
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap()).canonicalize().unwrap();
    let data = std::env::temp_dir().join(format!("hstudio-empty-transition-{}", uuid::Uuid::new_v4()));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let state = CoreState::new(data.clone(), resources).unwrap();
    let mut configuration = state.settings_snapshot().unwrap();
    configuration.api_port=port; configuration.context_size=4096; configuration.gpu_layers="0".into();
    state.persist_settings(configuration.clone()).unwrap();
    state.start_runner().unwrap();
    let base=state.endpoint().unwrap();
    configuration.model_profiles.push(settings::ModelProfile {
        id:"first".into(), api_alias:"first".into(), model_path:model.to_string_lossy().into(), ..Default::default()
    });
    state.persist_settings(configuration.clone()).unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(reply)=state.client.get(format!("{base}/models")).send().await {
                if let Ok(value)=reply.json::<Value>().await {
                    if value["data"][0]["status"]["value"]=="unloaded" {break;}
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.expect("First profile must be published without loading its weights");
    let response=state.client.post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":"first","messages":[{"role":"user","content":"Say hello."}],"max_tokens":8,"stream":false}))
        .send().await.unwrap();
    assert!(response.status().is_success(), "{}",response.text().await.unwrap());
    configuration.model_profiles[0].enabled=false;
    assert!(state.persist_settings(configuration.clone()).unwrap_err().contains("Stop the provider"));
    state.stop_runner().unwrap();
    state.persist_settings(configuration).unwrap();
    state.start_runner().unwrap();
    let models:Value=state.client.get(format!("{base}/v1/models")).send().await.unwrap().json().await.unwrap();
    assert_eq!(models["data"],json!([]));
    assert!(state.is_runner_running());
    state.stop_runner().unwrap();
    drop(state);
    std::fs::remove_dir_all(data).unwrap();
}
