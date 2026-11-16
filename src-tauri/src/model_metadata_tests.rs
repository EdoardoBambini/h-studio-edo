use super::*;
use crate::model_api::{ApiServer, ModelDetails};
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, Response, StatusCode},
    routing::any,
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    net::TcpListener,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

fn input(base: &str) -> ExternalModelInput {
    serde_json::from_value(json!({"providerId":"test","providerName":"Test","baseUrl":base,"modelId":"selected","displayName":"Selected","apiKey":"fixture-key"})).unwrap()
}
#[test]
fn exact_ids_known_limits_and_unknown_reasoning_are_preserved() {
    let data = json!({"data":[{"id":"neighbour","context_length":999999,"reasoning_effort_levels":["wrong"]},
        {"id":"selected","context_length":8192,"meta":{"n_ctx_train":131072},"supported_parameters":["reasoning","tools"]}]});
    let found = discovery::selected(&data, "selected").unwrap();
    assert_eq!(found.context_tokens, Some(8192));
    assert_eq!(found.model_context_tokens, Some(131072));
    assert_eq!(found.capabilities.reasoning, Some(true));
    assert!(found.capabilities.reasoning_effort_levels.is_none());
    assert!(discovery::selected(&data, "missing").is_none());
    assert!(discovery::selected(&json!({"data":[{"id":"selected"}]}), "selected").is_none());
    let native = discovery::selected(
        &json!({"data":[{"id":"selected","meta":{"n_ctx_train":65536}}]}),
        "selected",
    )
    .unwrap();
    assert_eq!(native.context_tokens, Some(65536));
}
#[test]
fn own_metadata_round_trips_and_invalid_efforts_are_not_invented() {
    let details = ModelDetails {
        context_tokens: Some(32768),
        model_context_tokens: Some(131072),
        capabilities: crate::gguf::ModelCapabilities {
            reasoning_effort_levels: Some(vec!["low".into(), "high".into()]),
            reasoning_effort_default: Some("high".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let data = json!({"data":[{"id":"selected","h_studio":{"schema_version":1,"model":details},"meta":{"n_ctx_train":131072}}]});
    let found = discovery::selected(&data, "selected").unwrap();
    assert_eq!(found.context_tokens, Some(32768));
    assert_eq!(
        found.capabilities.reasoning_effort_default.as_deref(),
        Some("high")
    );
    for invalid in [
        json!(["high", "bad value"]),
        json!([1, 2]),
        json!("low,high"),
    ] {
        let data = json!({"data":[{"id":"selected","context_length":8192,"reasoning_effort_levels":invalid,"reasoning_effort_default":"high"}]});
        let found = discovery::selected(&data, "selected").unwrap();
        assert!(found.capabilities.reasoning_effort_levels.is_none());
        assert!(found.capabilities.reasoning_effort_default.is_none());
    }
    let data = json!({"data":[{"id":"selected","context_length":8192,"capabilities":{"reasoning":false},"reasoning_effort_levels":["high"]}]});
    assert!(discovery::selected(&data, "selected")
        .unwrap()
        .capabilities
        .reasoning_effort_levels
        .is_none());
}
#[test]
fn offline_catalog_uses_headers_and_never_exposes_paths_or_hidden_profiles() {
    let root = std::env::temp_dir().join(format!("ld-metadata-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("private-model.gguf");
    let text = |v: &str| {
        let mut b = (v.len() as u64).to_le_bytes().to_vec();
        b.extend(v.as_bytes());
        b
    };
    let entries=vec![("general.architecture",8u32,text("llama")),("llama.context_length",4,131072u32.to_le_bytes().to_vec()),
        ("tokenizer.chat_template",8,text("{% if reasoning_effort not in ['low','high'] %}{{ raise_exception('bad') }}{% endif %}"))];
    let mut bytes = b"GGUF".to_vec();
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend((entries.len() as u64).to_le_bytes());
    for (key, kind, value) in entries {
        bytes.extend(text(key));
        bytes.extend(kind.to_le_bytes());
        bytes.extend(value);
    }
    fs::write(&path, bytes).unwrap();
    let profile = crate::settings::ModelProfile {
        id: "p".into(),
        api_alias: "selected".into(),
        model_path: path.to_string_lossy().into(),
        temperature: Some(0.4),
        ..Default::default()
    };
    let mut hidden = profile.clone();
    hidden.id = "hidden".into();
    hidden.api_alias = "hidden".into();
    hidden.enabled = false;
    let settings = crate::settings::Settings {
        context_size: 32768,
        model_profiles: vec![profile, hidden],
        ..Default::default()
    };
    let catalog = crate::model_api::catalog(&settings);
    assert_eq!(catalog["data"].as_array().unwrap().len(), 1);
    let entry = &catalog["data"][0];
    assert_eq!(entry["context_length"], 32768);
    assert_eq!(entry["meta"]["n_ctx_train"], 131072);
    assert_eq!(entry["reasoning_effort_levels"], json!(["low", "high"]));
    assert_eq!(entry["h_studio"]["model"]["defaults"]["temperature"], 0.4);
    assert!(!catalog.to_string().contains("private-model"));
    let found = discovery::selected(&catalog, "selected").unwrap();
    assert_eq!(found.context_tokens, Some(32768));
    assert_eq!(
        found.capabilities.reasoning_effort_levels.unwrap(),
        vec!["low", "high"]
    );
    fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn refresh_imports_only_selected_model_uses_auth_preserves_manual_context_and_credentials() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app=Router::new().fallback(any(move|request:Request|{let seen=seen.clone();async move{
        assert_eq!(request.method(),"GET");assert_eq!(request.uri().path(),"/v1/models");assert_eq!(request.headers()[header::AUTHORIZATION],"Bearer fixture-key");seen.fetch_add(1,Ordering::SeqCst);
        Json(json!({"data":[{"id":"neighbour","context_length":999999},{"id":"selected","context_length":8192,"reasoning_effort_levels":["low","high"],"capabilities":{"tool_calls":true}}]}))
    }}));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = std::env::temp_dir().join(format!("ld-discovery-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let saved = store.save(input(&base)).unwrap();
    let found = store.refresh_metadata(&saved.id).await.unwrap();
    assert_eq!(found.context_tokens, Some(8192));
    assert_eq!(found.reasoning_effort_levels, vec!["low", "high"]);
    assert_eq!(store.list().unwrap().len(), 1);
    let mut edit = input(&base);
    edit.id = Some(saved.id.clone());
    edit.api_key = None;
    edit.context_tokens = Some(4096);
    store.save(edit).unwrap();
    assert_eq!(
        store
            .refresh_metadata(&saved.id)
            .await
            .unwrap()
            .context_tokens,
        Some(4096)
    );
    assert!(store.get(&saved.id).unwrap().has_api_key);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    drop(store);
    let restored = ExternalModelStore::new(&root).unwrap();
    assert_eq!(
        restored
            .get(&saved.id)
            .unwrap()
            .metadata
            .unwrap()
            .capabilities
            .tool_calls,
        Some(true)
    );
    server.abort();
    fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn local_catalog_is_passive_and_proxy_streams_then_releases_its_port() {
    let backend = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_url = format!("http://{}", backend.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let app = Router::new().fallback(any(move |request: Request| {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            if request.uri().path() == "/v1/chat/completions" {
                let bytes = to_bytes(request.into_body(), 4096).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&bytes).unwrap()["model"],
                    "selected"
                );
                let stream =
                    futures_util::stream::iter(vec![Ok::<_, std::io::Error>("data: first\n\n")])
                        .chain(futures_util::stream::once(async {
                            tokio::time::sleep(Duration::from_millis(600)).await;
                            Ok("data: [DONE]\n\n")
                        }));
                Response::builder()
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap()
            } else {
                Response::builder()
                    .status(StatusCode::IM_A_TEAPOT)
                    .body(Body::from("unchanged"))
                    .unwrap()
            }
        }
    }));
    let task = tokio::spawn(async move { axum::serve(backend, app).await.unwrap() });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = ApiServer::start(
        listener,
        backend_url,
        json!({"object":"list","data":[{"id":"selected","context_length":32768}]}),
    )
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{address}");
    let data = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(data["data"][0]["context_length"], 32768);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        client
            .get(format!("{base}/v1/models"))
            .header("Origin", "https://other.example")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = client.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::IM_A_TEAPOT);
    assert_eq!(response.text().await.unwrap(), "unchanged");
    let mut stream = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({"model":"selected"}))
        .send()
        .await
        .unwrap()
        .bytes_stream();
    let first = tokio::time::timeout(Duration::from_millis(300), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(&first[..], b"data: first\n\n");
    drop(stream);
    drop(server);
    let _free = TcpListener::bind(address).expect("API port not released");
    task.abort();
}
#[tokio::test]
async fn native_fallback_and_identity_changes_refresh_only_the_existing_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app=Router::new().fallback(any(|request:Request|async move {
        assert_eq!(request.method(),"GET");assert_eq!(request.headers()[header::AUTHORIZATION],"Bearer fixture-key");
        if ["/v1/models", "/api/v1/models"].contains(&request.uri().path()) { return Response::builder().status(404).body(Body::empty()).unwrap(); }
        assert_eq!(request.uri().path(),"/models");
        Response::builder().header(header::CONTENT_TYPE,"application/json").body(Body::from(json!({"data":[
            {"id":"selected","meta":{"n_ctx_train":8192}},{"id":"neighbour","context_length":4096}]}).to_string())).unwrap()
    }));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = std::env::temp_dir().join(format!("ld-fallback-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let saved = store.save(input(&base)).unwrap();
    assert_eq!(
        store
            .refresh_metadata(&saved.id)
            .await
            .unwrap()
            .context_tokens,
        Some(8192)
    );
    let mut edit = input(&base);
    edit.id = Some(saved.id.clone());
    edit.model_id = "neighbour".into();
    edit.api_key = None;
    edit.context_tokens = Some(8192);
    let changed = store.save(edit).unwrap();
    assert!(changed.context_tokens.is_none());
    assert!(changed.metadata.is_none());
    let changed = store.refresh_metadata(&saved.id).await.unwrap();
    assert_eq!(changed.context_tokens, Some(4096));
    assert_eq!(changed.id, saved.id);
    assert_eq!(store.list().unwrap().len(), 1);
    let mut missing = input(&base);
    missing.id = Some(saved.id.clone());
    missing.api_key = None;
    missing.model_id = "not-published".into();
    missing.context_tokens = Some(4096);
    store.save(missing).unwrap();
    let unknown = store.refresh_metadata(&saved.id).await.unwrap();
    assert!(unknown.context_tokens.is_none());
    assert!(unknown.reasoning_effort_levels.is_empty());
    assert_eq!(store.list().unwrap().len(), 1);
    task.abort();
    fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn metadata_redirects_never_forward_authentication_or_break_manual_connections() {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect = format!("http://{}/steal", target.local_addr().unwrap());
    let stolen = Arc::new(AtomicUsize::new(0));
    let seen = stolen.clone();
    let target_task = tokio::spawn(async move {
        axum::serve(
            target,
            Router::new().fallback(any(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                async { "unexpected" }
            })),
        )
        .await
        .unwrap()
    });
    let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", source.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            source,
            Router::new().fallback(any(move || {
                let location = redirect.clone();
                async move {
                    Response::builder()
                        .status(302)
                        .header(header::LOCATION, location)
                        .body(Body::empty())
                        .unwrap()
                }
            })),
        )
        .await
        .unwrap()
    });
    let root = std::env::temp_dir().join(format!("ld-no-redirect-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let mut manual = input(&base);
    manual.context_tokens = Some(4096);
    let saved = store.save(manual).unwrap();
    let found = store.refresh_metadata(&saved.id).await.unwrap();
    assert_eq!(found.context_tokens, Some(4096));
    assert!(found.metadata.is_none());
    assert!(found.has_api_key);
    assert_eq!(stolen.load(Ordering::SeqCst), 0);
    assert_eq!(store.list().unwrap().len(), 1);
    task.abort();
    target_task.abort();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn lmstudio_native_metadata_uses_exact_ids_and_loaded_context_without_invented_levels() {
    let native = json!({"models":[
        {"key":"neighbour","display_name":"selected","max_context_length":999999},
        {"key":"selected","architecture":"qwen35","quantization":{"name":"Q4_K_M"},"max_context_length":131072,
         "loaded_instances":[{"id":"custom-alias","config":{"context_length":4096}}],
         "capabilities":{"trained_for_tool_use":true,"reasoning":{"allowed_options":["low","medium","high"],"default":"medium"}}}
    ]});
    for id in ["selected", "custom-alias"] {
        let found = discovery::selected_lmstudio(&native, id).unwrap();
        assert_eq!(found.context_tokens, Some(4096));
        assert_eq!(found.model_context_tokens, Some(131072));
        assert_eq!(found.architecture.as_deref(), Some("qwen35"));
        assert_eq!(found.quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(found.capabilities.tool_calls, Some(true));
        assert_eq!(
            found.capabilities.reasoning_effort_levels,
            Some(vec!["low".into(), "medium".into(), "high".into()])
        );
        assert_eq!(
            found.capabilities.reasoning_effort_default.as_deref(),
            Some("medium")
        );
    }
    assert!(discovery::selected_lmstudio(&native, "missing").is_none());
    let toggle = json!({"models":[{"key":"selected","max_context_length":65536,"loaded_instances":[],"capabilities":{"reasoning":{"allowed_options":["off","on"],"default":"on"}}}]});
    let found = discovery::selected_lmstudio(&toggle, "selected").unwrap();
    assert_eq!(
        found.context_tokens, None,
        "Training maximum is not a loaded context allocation"
    );
    assert_eq!(found.capabilities.thinking_toggle, Some(true));
    assert_eq!(found.capabilities.reasoning_effort, Some(false));
    assert!(found.capabilities.reasoning_effort_levels.is_none());
    let ambiguous = json!({"models":[{"key":"selected","loaded_instances":[{"id":"one","config":{"context_length":4096}},{"id":"two","config":{"context_length":8192}}]}]});
    assert_eq!(
        discovery::selected_lmstudio(&ambiguous, "selected")
            .unwrap()
            .context_tokens,
        None
    );
    assert_eq!(
        discovery::selected_lmstudio(&ambiguous, "two")
            .unwrap()
            .context_tokens,
        Some(8192)
    );
    assert!(discovery::selected_lmstudio(
        &json!({"models":[{"key":"selected"},{"key":"selected"}]}),
        "selected"
    )
    .is_none());
}

#[test]
fn ollama_native_metadata_preserves_unknown_context_and_explicit_controls() {
    let mut native = json!({"model_info":{"general.architecture":"qwen35","general.parameter_count":27000000000u64,"qwen35.context_length":262144},
        "details":{"quantization_level":"Q4_K_M"},"capabilities":["completion","thinking","tools"],"thinking":{"values":[false,true],"default":true}});
    let found = discovery::selected_ollama(&native).unwrap();
    assert_eq!(found.model_context_tokens, Some(262144));
    assert_eq!(
        found.context_tokens, None,
        "The training limit must not be advertised as a runtime allocation"
    );
    assert_eq!(found.parameter_count, Some(27000000000));
    assert_eq!(found.capabilities.tool_calls, Some(true));
    assert_eq!(found.capabilities.thinking_toggle, Some(true));
    assert_eq!(found.capabilities.reasoning_effort, Some(false));
    assert!(found.capabilities.reasoning_effort_levels.is_none());
    native["parameters"] = json!("temperature 0.8\nnum_ctx 8192\n");
    native["thinking"] = json!({"values":["low","high"],"default":"high"});
    let found = discovery::selected_ollama(&native).unwrap();
    assert_eq!(found.context_tokens, Some(8192));
    assert_eq!(
        found.capabilities.reasoning_effort_levels,
        Some(vec!["low".into(), "high".into()])
    );
    assert_eq!(
        found.capabilities.reasoning_effort_default.as_deref(),
        Some("high")
    );
    native["thinking"] = json!({"values":["low","high"],"default":"medium"});
    assert!(discovery::selected_ollama(&native)
        .unwrap()
        .capabilities
        .reasoning_effort_levels
        .is_none());
    assert!(discovery::selected_ollama(&json!({"data":[]})).is_none());
    assert!(discovery::selected(&json!({"data":[{"id":"selected","context_length":4096},{"id":"selected","context_length":8192}]}),"selected").is_none());
}

#[tokio::test]
async fn native_lmstudio_lookup_keeps_reverse_proxy_prefix_and_never_loads_a_model() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/proxy/v1", listener.local_addr().unwrap());
    let app=Router::new().fallback(any(move |request:Request| {let seen=seen.clone(); async move {
        assert_eq!(request.method(),"GET");
        assert_eq!(request.headers()[header::AUTHORIZATION],"Bearer fixture-key");
        let path=request.uri().path().to_owned();seen.lock().unwrap().push(path.clone());
        let value=match path.as_str() {
            "/proxy/v1/models" => json!({"data":[{"id":"selected"},{"id":"neighbour"}]}),
            "/proxy/api/v1/models" => json!({"models":[{"key":"selected","loaded_instances":[{"id":"selected","config":{"context_length":4096}}],"max_context_length":131072,"capabilities":{"trained_for_tool_use":true,"reasoning":{"allowed_options":["low","high"],"default":"high"}}}]}),
            "/proxy/models" => return Response::builder().status(404).body(Body::empty()).unwrap(),
            _ => panic!("Unexpected metadata route {path}"),
        };
        Json(value).into_response()
    }}));
    use axum::response::IntoResponse;
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = std::env::temp_dir().join(format!("hstudio-lm-native-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let saved = store.save(input(&base)).unwrap();
    let found = store.refresh_metadata(&saved.id).await.unwrap();
    assert_eq!(found.context_tokens, Some(4096));
    assert_eq!(found.reasoning_effort_levels, vec!["low", "high"]);
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(
        *calls.lock().unwrap(),
        vec!["/proxy/v1/models", "/proxy/models", "/proxy/api/v1/models"]
    );
    server.abort();
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn native_ollama_lookup_posts_only_selected_show_and_reads_loaded_context() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/ollama/v1", listener.local_addr().unwrap());
    let app=Router::new().fallback(any(move |request:Request| {let seen=seen.clone(); async move {
        assert_eq!(request.headers()[header::AUTHORIZATION],"Bearer fixture-key");
        let path=request.uri().path().to_owned();let method=request.method().clone();seen.lock().unwrap().push((method.to_string(),path.clone()));
        let value=match path.as_str() {
            "/ollama/v1/models" => json!({"data":[{"id":"selected"},{"id":"neighbour"}]}),
            "/ollama/api/show" => {
                assert_eq!(method,"POST");
                let bytes=to_bytes(request.into_body(),4096).await.unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(),json!({"model":"selected","verbose":false}));
                json!({"model_info":{"general.architecture":"qwen35","qwen35.context_length":262144},"parameters":"num_ctx 2048","capabilities":["thinking","tools"],"thinking":{"values":["low","high"],"default":"high"}})
            }
            "/ollama/api/ps" => {assert_eq!(method,"GET");json!({"models":[{"name":"neighbour","context_length":999999},{"name":"selected","model":"selected","context_length":8192}]})},
            "/ollama/models" | "/ollama/api/v1/models" => return Response::builder().status(404).body(Body::empty()).unwrap(),
            _=>panic!("Unexpected metadata route {path}"),
        };Json(value).into_response()
    }}));
    use axum::response::IntoResponse;
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = std::env::temp_dir().join(format!("hstudio-ollama-native-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let saved = store.save(input(&base)).unwrap();
    let found = store.refresh_metadata(&saved.id).await.unwrap();
    assert_eq!(found.context_tokens, Some(8192));
    assert_eq!(found.metadata.unwrap().model_context_tokens, Some(262144));
    assert_eq!(found.reasoning_effort_levels, vec!["low", "high"]);
    assert_eq!(store.list().unwrap().len(), 1);
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.iter().filter(|(method, _)| method == "POST").count(),
        1
    );
    assert!(calls
        .iter()
        .all(|(_, path)| !path.contains("load") && !path.contains("chat")));
    server.abort();
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn native_discovery_rejects_redirects_oversized_bodies_and_unconfirmed_ollama_ids() {
    use axum::response::IntoResponse;
    let leaked = Arc::new(AtomicUsize::new(0));
    let observed = leaked.clone();
    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect = format!("http://{}/secret-target", other.local_addr().unwrap());
    let other_task = tokio::spawn(async move {
        axum::serve(
            other,
            Router::new().fallback(any(move || {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    Json(json!({}))
                }
            })),
        )
        .await
        .unwrap()
    });
    let show_calls = Arc::new(AtomicUsize::new(0));
    let seen = show_calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(any(move |request: Request| {
        let redirect = redirect.clone();
        let seen = seen.clone();
        async move {
            let path = request.uri().path();
            if path.ends_with("/api/show") {
                seen.fetch_add(1, Ordering::SeqCst);
                return Json(json!({})).into_response();
            }
            if path.ends_with("/v1/models") && !path.contains("/api/") {
                let id = if path.starts_with("/unconfirmed/") {
                    "neighbour"
                } else {
                    "selected"
                };
                return Json(json!({"data":[{"id":id}]})).into_response();
            }
            if path == "/redirect/api/v1/models" {
                return Response::builder()
                    .status(302)
                    .header(header::LOCATION, redirect)
                    .body(Body::empty())
                    .unwrap();
            }
            if path == "/oversized/api/v1/models" {
                // No Content-Length: enforce the streamed byte limit as well.
                let stream = futures_util::stream::iter(
                    (0..33).map(|_| Ok::<_, std::io::Error>(vec![b' '; 65536])),
                );
                return Response::new(Body::from_stream(stream));
            }
            if path == "/unconfirmed/api/v1/models" {
                return Json(json!({"models":[{"key":"neighbour","max_context_length":131072}]}))
                    .into_response();
            }
            Response::builder().status(404).body(Body::empty()).unwrap()
        }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = std::env::temp_dir().join(format!(
        "hstudio-native-metadata-failures-{}",
        Uuid::new_v4()
    ));
    let store = ExternalModelStore::new(&root).unwrap();
    for case in ["redirect", "oversized", "unconfirmed"] {
        let saved = store.save(input(&format!("{base}/{case}/v1"))).unwrap();
        let found = store.refresh_metadata(&saved.id).await.unwrap();
        assert_eq!(found.context_tokens, None);
        assert!(found.reasoning_effort_levels.is_empty());
        if case == "unconfirmed" {
            assert!(
                found.metadata.is_none(),
                "Neither the requested ID nor a neighbour may be inferred"
            );
        } else {
            assert_eq!(
                found.metadata.unwrap().provider.unwrap().id,
                "openai-compatible"
            );
        }
    }
    assert_eq!(
        leaked.load(Ordering::SeqCst),
        0,
        "Redirects must not forward credentials"
    );
    assert_eq!(
        show_calls.load(Ordering::SeqCst),
        2,
        "A selected model ID must be confirmed before read-only show"
    );
    task.abort();
    other_task.abort();
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn truncated_metadata_transport_never_accepts_a_valid_json_prefix() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 4096];
        let _ = stream.read(&mut request).await.unwrap();
        let body = json!({"data":[{"id":"selected","context_length":131072}]}).to_string();
        let response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len()+100,body);
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
    });
    let root = std::env::temp_dir().join(format!("hstudio-truncated-metadata-{}", Uuid::new_v4()));
    let store = ExternalModelStore::new(&root).unwrap();
    let saved = store.save(input(&base)).unwrap();
    let found = store.refresh_metadata(&saved.id).await.unwrap();
    assert!(found.metadata.is_none());
    assert_eq!(found.context_tokens, None);
    task.await.unwrap();
    fs::remove_dir_all(root).unwrap();
}

fn refreshed_fixture(version: usize) -> Value {
    json!({"data":[{"id":"selected","context_length":if version == 0 {4096} else {8192},
        "reasoning_effort_levels":if version == 0 {json!(["low","high"])} else {json!(["low","medium","xhigh"])},
        "capabilities":{"reasoning":true,"tool_calls":version == 0,"image_input":version == 0}}]})
}
async fn expire_metadata(store: &ExternalModelStore, id: &str) {
    let gate = store.metadata_refreshes.lock().unwrap().get(id).unwrap().clone();
    gate.lock().await.as_mut().unwrap().completed = std::time::Instant::now() - METADATA_REFRESH_TTL;
}
#[tokio::test]
async fn selected_metadata_refresh_deduplicates_updates_and_preserves_custom_context_and_transient_data() {
    let calls = Arc::new(AtomicUsize::new(0));let mode = Arc::new(AtomicUsize::new(0));
    let (count, version) = (calls.clone(),mode.clone());
    let app = Router::new().fallback(any(move |request: Request| {
        let (count,version) = (count.clone(),version.clone());
        async move {
            assert!(request.method() == "GET" || request.method() == "POST" && request.uri().path() == "/api/show");
            count.fetch_add(1,Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(30)).await;
            let mode = version.load(Ordering::SeqCst);
            let value = if mode == 2 {json!({"data":[{"id":"selected"}]})} else {refreshed_fixture(mode)};
            if mode >= 3 || mode == 2 && request.uri().path() != "/v1/models" {
                Response::builder().status(503).body(Body::empty()).unwrap()
            } else {Response::builder().header("content-type","application/json").body(Body::from(value.to_string())).unwrap()}
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let base = format!("http://{}/v1",listener.local_addr().unwrap());
    let server = tokio::spawn(async move {axum::serve(listener,app).await.unwrap()});
    let root = std::env::temp_dir().join(format!("hstudio-refresh-{}",Uuid::new_v4()));let store = ExternalModelStore::new(&root).unwrap();
    let mut custom = input(&base);custom.context_tokens = Some(32768);let saved = store.save(custom).unwrap();
    let (one,two,three) = tokio::join!(store.refresh_metadata_if_stale(&saved.id),store.refresh_metadata_if_stale(&saved.id),store.refresh_metadata_if_stale(&saved.id));
    for result in [one,two,three] {let result = result.unwrap();assert_eq!(result.context_tokens,Some(32768));assert_eq!(result.reasoning_effort_levels,vec!["low","high"]);}
    assert_eq!(calls.load(Ordering::SeqCst),1);
    mode.store(1,Ordering::SeqCst);expire_metadata(&store,&saved.id).await;
    let fresh = store.refresh_metadata_if_stale(&saved.id).await.unwrap();assert_eq!(fresh.reasoning_effort_levels,vec!["low","medium","xhigh"]);
    let metadata = fresh.metadata.unwrap();assert_eq!(metadata.context_tokens,Some(8192));assert_eq!(metadata.capabilities.tool_calls,Some(false));assert_eq!(metadata.capabilities.image_input,Some(false));
    assert_eq!(fresh.context_tokens,Some(32768));assert_eq!(calls.load(Ordering::SeqCst),2);
    mode.store(2,Ordering::SeqCst);expire_metadata(&store,&saved.id).await;
    let fallback = store.refresh_metadata_if_stale(&saved.id).await.unwrap();assert_eq!(fallback.reasoning_effort_levels,vec!["low","medium","xhigh"]);assert_eq!(fallback.metadata.unwrap().capabilities.image_input,Some(false));
    mode.store(3,Ordering::SeqCst);expire_metadata(&store,&saved.id).await;
    let retained = store.refresh_metadata_if_stale(&saved.id).await.unwrap();let after_failure = calls.load(Ordering::SeqCst);
    assert_eq!(retained.reasoning_effort_levels,vec!["low","medium","xhigh"]);store.refresh_metadata_if_stale(&saved.id).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst),after_failure,"failed reads must back off too");
    server.abort();std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn authoritative_unknown_metadata_replaces_old_values_without_a_speculative_merge() {
    let old = discovery::selected(&refreshed_fixture(0),"selected").unwrap();
    let fresh = discovery::selected(&json!({"data":[{"id":"selected","h_studio":{"schema_version":1,"model":{}}}]}),"selected").unwrap();
    let merged = retain_known_metadata(fresh,Some(&old));assert!(merged.capabilities.reasoning_effort_levels.is_none());assert!(merged.capabilities.tool_calls.is_none());
    let off = discovery::selected(&json!({"data":[{"id":"selected","capabilities":{"reasoning":false}}]}),"selected").unwrap();
    let merged = retain_known_metadata(off,Some(&old));assert_eq!(merged.capabilities.reasoning,Some(false));assert!(merged.capabilities.reasoning_effort_levels.is_none());
}
#[tokio::test]
async fn refresh_cannot_publish_after_connection_edit_or_deletion() {
    for delete in [false,true] {
        let entered = Arc::new(tokio::sync::Notify::new());let release = Arc::new(tokio::sync::Notify::new());let (seen,done) = (entered.clone(),release.clone());
        let app = Router::new().fallback(any(move || {let (seen,done)=(seen.clone(),done.clone());async move {seen.notify_one();done.notified().await;Json(refreshed_fixture(0))}}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let base = format!("http://{}/v1",listener.local_addr().unwrap());
        let server = tokio::spawn(async move {axum::serve(listener,app).await.unwrap()});let root = std::env::temp_dir().join(format!("hstudio-refresh-race-{}",Uuid::new_v4()));
        let store = Arc::new(ExternalModelStore::new(&root).unwrap());let saved = store.save(input(&base)).unwrap();let (reading,id) = (store.clone(),saved.id.clone());
        let pending = tokio::spawn(async move {reading.refresh_metadata_if_stale(&id).await});entered.notified().await;
        if delete {store.delete(&saved.id).unwrap();} else {let mut edit = input("http://127.0.0.1:1/v1");edit.id=Some(saved.id.clone());edit.api_key=Some("new-test-key".into());store.save(edit).unwrap();}
        release.notify_one();let result=pending.await.unwrap();
        if delete {assert!(result.is_err());assert!(store.list().unwrap().is_empty());} else {let kept=result.unwrap();assert_eq!(kept.base_url,"http://127.0.0.1:1/v1");assert!(kept.metadata.is_none());}
        server.abort();std::fs::remove_dir_all(root).unwrap();
    }
}
