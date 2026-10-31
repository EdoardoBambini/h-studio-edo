//! Opt-in real owned engine + LAN authentication and private tunnel validation.
use h_studio_lib::{
    remote,
    settings::{LanAccessSettings, ModelProfile, Settings, SshAccessSettings},
    CoreState,
};
use reqwest::StatusCode;
use std::{
    fs,
    net::TcpListener,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Owned(CoreState);
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.0.stop_runner();
    }
}

#[tokio::test]
#[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
async fn owned_gateway_checks_lan_authentication_and_private_tunnel() {
    let model =
        PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("smoke model required"))
            .canonicalize()
            .unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"))
        .canonicalize()
        .unwrap();
    let root =
        std::env::temp_dir().join(format!("h-studio-gateway-smoke-{}", uuid::Uuid::new_v4()));
    let state = CoreState::new(root.clone(), resources).unwrap();
    let _owned = Owned(state.clone());
    let reservations: Vec<_> = (0..3)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let ports: Vec<_> = reservations
        .iter()
        .map(|listener| listener.local_addr().unwrap().port())
        .collect();
    let configuration = Settings {
        api_port: ports[0],
        gpu_layers: "0".into(),
        context_size: 2048,
        download_directory: root.join("downloads").to_string_lossy().into(),
        model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
        model_profiles: vec![ModelProfile {
            id: "smoke".into(),
            api_alias: "smoke".into(),
            model_path: model.to_string_lossy().into(),
            ..Default::default()
        }],
        lan_access: LanAccessSettings {
            enabled: true,
            bind_address: "127.0.0.1".into(),
            port: ports[1],
            advertised_host: String::new(),
            ..Default::default()
        },
        ssh_access: SshAccessSettings {enabled: true, port: ports[2]},
        ..Default::default()
    };
    drop(reservations);
    state.persist_settings(configuration.clone()).unwrap();
    state.start_runner().unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !client
        .get(format!(
            "http://127.0.0.1:{}/health",
            configuration.api_port
        ))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
    {
        assert!(Instant::now() < deadline, "owned engine did not start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    remote::sync(&state).await.unwrap();
    let lan = remote::lan_status(&state).await;
    assert!(lan.running && lan.configured, "{lan:?}");
    let retired = remote::status(&state).await;
    assert!(!retired.running && !retired.configured);
    let base = format!("http://127.0.0.1:{}", configuration.lan_access.port);
    let tunnel = format!("http://127.0.0.1:{}", configuration.ssh_access.port);
    // This is the loopback endpoint reached *after* OS SSH authentication.
    // Never install/start a real SSH daemon or change a host firewall in tests.
    assert_eq!(client.get(format!("{tunnel}/v1/models")).send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(client.get(format!("{tunnel}/v1/models")).header("Origin", "https://unrelated.example").send().await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(client.post(format!("{tunnel}/models/load")).send().await.unwrap().status(), StatusCode::NOT_FOUND);
    let key = remote::reveal_key(&state).await.unwrap();
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .bearer_auth("wrong")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .bearer_auth(&key)
            .header("Origin", "https://unrelated.example")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .post(format!("{base}/models/load"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let advertised: serde_json::Value = client.get(format!("{base}/v1/models"))
        .bearer_auth(&key).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(advertised["data"][0]["context_length"], 2048);
    assert_eq!(advertised["data"][0]["h_studio"]["schema_version"], 1);
    assert!(!advertised.to_string().contains(model.to_str().unwrap()));
    // The first inference request also cold-loads weights. Keep the short
    // control-request timeout above, but allow model startup on shared CI CPUs.
    let completion: serde_json::Value = client.post(format!("{base}/v1/chat/completions")).bearer_auth(&key)
        .timeout(Duration::from_secs(120))
        .json(&serde_json::json!({"model":"smoke","messages":[{"role":"user","content":"Say hello."}],"max_tokens":4,"temperature":0}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert!(completion["usage"]["completion_tokens"].as_u64().unwrap() > 0);
    let snapshot = state.snapshot().await.unwrap();
    for value in [
        serde_json::to_string(&snapshot).unwrap(),
        serde_json::to_string(&lan).unwrap(),
        serde_json::to_string(&retired).unwrap(),
        serde_json::to_string(&remote::lan_status(&state).await).unwrap(),
    ] {
        assert!(
            !value.contains(&key),
            "credential leaked into status/health/snapshot"
        );
    }
    let replacement = remote::rotate_key(&state).await.unwrap();
    assert_ne!(key, replacement);
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .bearer_auth(&replacement)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let mut changed = state.settings_snapshot().unwrap();
    changed.ssh_access.enabled = false;
    state.persist_settings(changed).unwrap();
    remote::sync(&state).await.unwrap();
    assert!(client.get(format!("{tunnel}/v1/models")).send().await.is_err());
    assert!(remote::lan_status(&state).await.running, "Stopping tunnel access must not stop LAN");
    state.stop_runner().unwrap();
    remote::sync(&state).await.unwrap();
    assert!(!remote::lan_status(&state).await.running);
    assert!(client.get(format!("{base}/v1/models")).send().await.is_err());
    fs::remove_dir_all(root).unwrap();
}
