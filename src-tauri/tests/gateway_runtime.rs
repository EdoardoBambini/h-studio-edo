//! Opt-in real owned engine + authenticated TLS gateway validation.
use llama_deck_lib::{
    remote,
    settings::{ModelProfile, RemoteAccessSettings, Settings},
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
#[ignore = "Requires LLAMA_DECK_TEST_MODEL and the bundled native runtime"]
async fn owned_gateway_checks_authentication_tls_and_private_upstream() {
    let model =
        PathBuf::from(std::env::var_os("LLAMA_DECK_TEST_MODEL").expect("smoke model required"))
            .canonicalize()
            .unwrap();
    let resources = std::env::var_os("LLAMA_DECK_TEST_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"))
        .canonicalize()
        .unwrap();
    let root =
        std::env::temp_dir().join(format!("llama-deck-gateway-smoke-{}", uuid::Uuid::new_v4()));
    let state = CoreState::new(root.clone(), resources).unwrap();
    let _owned = Owned(state.clone());
    let reservations: Vec<_> = (0..2)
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
        remote_access: RemoteAccessSettings {
            enabled: true,
            bind_address: "127.0.0.1".into(),
            port: ports[1],
            advertised_host: "127.0.0.1".into(),
            ..Default::default()
        },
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
    assert!(remote::check(&state, "lan")
        .await
        .unwrap_err()
        .contains("Only HTTPS"));
    let legacy = remote::lan_status(&state).await;
    assert!(!legacy.running && !legacy.configured && legacy.url.is_none());
    let https = remote::check(&state, "https").await.unwrap();
    assert!(
        https.listener_ready && https.authentication_valid && https.upstream_ready,
        "{https:?}"
    );
    assert_eq!(https.tls_trusted, Some(true));
    assert_eq!(https.advertised_host_matches, Some(true));
    assert_eq!(https.external_reachability, "not-tested");
    let base = format!("https://127.0.0.1:{}", configuration.remote_access.port);
    assert!(
        client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .is_err(),
        "A client without the installation's CA must reject managed TLS"
    );
    let ca = remote::status(&state).await.ca_certificate.unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_pem(ca.as_bytes()).unwrap())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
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
    assert_eq!(advertised["data"][0]["llama_deck"]["schema_version"], 1);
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
        serde_json::to_string(&legacy).unwrap(),
        serde_json::to_string(&https).unwrap(),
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
    changed.remote_access.advertised_host = "wrong.example".into();
    state.persist_settings(changed).unwrap();
    let wrong_host = remote::check(&state, "https").await.unwrap();
    assert_eq!(wrong_host.tls_trusted, Some(false));
    assert_eq!(wrong_host.advertised_host_matches, Some(false));
    assert!(!wrong_host.authentication_valid);
    state.stop_runner().unwrap();
    remote::sync(&state).await.unwrap();
    let stopped = remote::check(&state, "https").await.unwrap();
    assert!(!stopped.listener_ready && !stopped.upstream_ready);
    fs::remove_dir_all(root).unwrap();
}
