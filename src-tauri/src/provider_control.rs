//! Explicit model controls share the provider owner's authenticated lifecycle.
//! They never send an inference prompt or expose native router management routes.
use crate::{model_api, service, CoreState};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use tauri::State;

async fn request(backend: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    if backend.is_empty() {
        return Err("No model engine is running".into());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let request = if let Some(body) = body {
        client.post(format!("{backend}{path}")).json(&body)
    } else {
        client
            .get(format!("{backend}{path}"))
            .timeout(if path.starts_with("/slots?") {
                Duration::from_secs(120)
            } else {
                Duration::from_secs(2)
            })
    };
    let mut response = request
        .send()
        .await
        .map_err(|_| "The model engine did not respond".to_owned())?;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "The model engine response was interrupted".to_owned())?
    {
        if bytes.len().saturating_add(chunk.len()) > 4 * 1024 * 1024 {
            return Err("The model control response exceeded its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        return Err(format!(
            "The model engine rejected the operation ({status}). Check the runtime log in Home for details."
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "The model engine returned an invalid response".into())
}
async fn unload(backend: &str, alias: &str) -> Result<(), String> {
    request(backend, "/models/unload", Some(json!({"model":alias}))).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())?;
    model_api::wait_until_unloaded(
        &client,
        backend,
        alias,
        tokio::time::Instant::now() + Duration::from_secs(30),
    )
    .await
}
fn rows(value: &Value) -> Result<&Vec<Value>, String> {
    value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "The model catalog is unavailable".into())
}
fn query(path: &str, alias: &str) -> String {
    format!(
        "{path}?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("model", alias)
            .append_pair("autoload", "false")
            .finish()
    )
}
fn control(core: &CoreState) -> Result<(model_api::ApiServer, String), String> {
    core.runner
        .lock()
        .map_err(|_| "Provider state unavailable")?
        .model_control()
}

// Called only while holding the API's exclusive image admission. Native
// activity is checked separately so a disconnected client cannot lose work.
pub(crate) async fn release_for_image(backend: &str) -> Result<bool, String> {
    if backend.is_empty() { return Ok(false); }
    let catalog = request(backend, "/models", None).await?;
    let mut released = false;
    for row in rows(&catalog)? {
        let Some(alias) = row["id"].as_str() else { continue };
        match row.pointer("/status/value").and_then(Value::as_str) {
            Some("loaded") if !native_busy(&request_text(backend, &query("/metrics", alias)).await?)? => {
                unload(backend, alias).await?;
                released = true;
                break;
            }
            _ => {}
        }
    }
    Ok(released)
}

pub(crate) async fn models(core: &CoreState) -> Result<Value, String> {
    let settings = core.settings_snapshot()?;
    let live = control(core).ok();
    let activity = live
        .as_ref()
        .map(|(api, _)| api.activity_snapshot())
        .unwrap_or_else(|| json!({}));
    let native = match live.as_ref() {
        Some((_, backend)) if !backend.is_empty() => Some(request(backend, "/models", None).await?),
        _ => None,
    };
    let native_rows: BTreeMap<&str, &Value> = native
        .as_ref()
        .map(rows)
        .transpose()?
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["id"].as_str()?, row)))
        .collect();
    let mut result = Vec::new();
    for profile in settings.effective_profiles() {
        let row = native_rows.get(profile.api_alias.as_str());
        let state = row
            .and_then(|row| row.pointer("/status/value"))
            .and_then(Value::as_str)
            .unwrap_or("unloaded");
        let transition = activity["transitioningAliases"]
            .as_array()
            .is_some_and(|aliases| aliases.iter().any(|alias| alias == &profile.api_alias));
        let busy = activity["busyAliases"]
            .as_array()
            .is_some_and(|aliases| aliases.iter().any(|alias| alias == &profile.api_alias));
        let queued = activity["waitingByAlias"][&profile.api_alias]
            .as_u64()
            .unwrap_or(0)
            > 0
            && state == "unloaded";
        let mut context = None;
        let mut sleeping = state == "sleeping";
        if matches!(state, "loaded" | "sleeping") {
            if let Some((_, backend)) = live.as_ref() {
                if let Ok(props) =
                    request(backend, &query("/props", &profile.api_alias), None).await
                {
                    context = props["default_generation_settings"]["n_ctx"]
                        .as_u64()
                        .filter(|n| *n > 0);
                    sleeping = props["is_sleeping"].as_bool().unwrap_or(sleeping);
                }
            }
        }
        let remaining = if !busy
            && !transition
            && state == "loaded"
            && !sleeping
            && settings.model_idle_timeout_seconds > 0
        {
            activity["lastRequestFinishedAt"][&profile.api_alias]
                .as_str()
                .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
                .map(|time| {
                    i64::from(settings.model_idle_timeout_seconds)
                        .saturating_sub(
                            chrono::Utc::now()
                                .signed_duration_since(time)
                                .num_seconds()
                                .max(0),
                        )
                        .max(0)
                })
        } else {
            None
        };
        result.push(json!({"id":profile.api_alias,"name":if profile.name.is_empty(){&profile.api_alias}else{&profile.name},
            "enabled":profile.enabled,"available":live.is_none() || row.is_some(),"state":if transition {"transitioning"}else if queued {"queued"}else if sleeping {"sleeping"}else{state},
            "activeRequests":activity["activeByAlias"][&profile.api_alias].as_u64().unwrap_or(0),"contextSize":context,
            "idleRemainingSeconds":remaining,"idleCountdownEstimated":true,
            "error":if live.is_some() && row.is_none() {Some("This model or one of its required files is unavailable. Check its model settings.")}
                else if row.is_some_and(|row|row.pointer("/status/failed")==Some(&Value::Bool(true))){Some("Model failed to load. Check the runtime log in Home.")}else{None}}));
        if let Some(progress)=live.as_ref().and_then(|(api,_)|api.loading_progress(&profile.api_alias,state)) {
            let row=result.last_mut().unwrap();row["loadProgress"]=progress["loadProgress"].clone();row["loadStage"]=progress["loadStage"].clone();
        }
    }
    let image_profiles = settings.image_profiles.iter().map(|profile| json!({
        "id":profile.id, "apiAlias":profile.api_alias, "name":profile.name, "enabled":profile.enabled,
    })).collect::<Vec<_>>();
    Ok(
        json!({"providerRunning":live.is_some(),"imageJob":core.image_jobs.snapshot(),"imageProfiles":image_profiles,"maxLoadedModels":settings.max_loaded_models,
        "idleTimeoutSeconds":settings.model_idle_timeout_seconds,"sharedMemoryScheduling":live.as_ref().is_some_and(|(api,_)|api.shared_memory_scheduling()),"models":result}),
    )
}

pub(crate) async fn change(core: CoreState, alias: String, load: bool) -> Result<(), String> {
    // This lock is taken on a blocking worker; snapshots remain responsive while
    // the native router loads/unloads. Stop/settings changes wait for completion.
    tokio::task::spawn_blocking(move || {
        let _operation = core
            .operation_gate
            .lock()
            .map_err(|_| "Provider operation unavailable")?;
        let settings = core.settings_snapshot()?;
        if !settings
            .model_profiles
            .iter()
            .any(|profile| profile.api_alias == alias)
        {
            return Err("This model configuration is unavailable".into());
        }
        let (api, backend) = control(&core)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let _load_guard = if load {
                api.acquire_model_load(&backend, &alias).await?
            } else {
                None
            };
            let _action = api.begin_model_action(&alias)?;
            let catalog = request(&backend, "/models", None).await?;
            let row = rows(&catalog)?
                .iter()
                .find(|row| row["id"] == alias)
                .ok_or("The model configuration is unavailable in the running provider")?;
            let state = row
                .pointer("/status/value")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            if matches!(state, "loading" | "unloading") {
                return Err("Wait for this model to finish loading or unloading".into());
            }
            let sleeping = state == "sleeping"
                || state == "loaded"
                    && request(&backend, &query("/props", &alias), None).await?["is_sleeping"]
                        == true;
            if load && state == "loaded" && !sleeping {
                return Ok(());
            }
            if !load && !matches!(state, "loaded" | "sleeping") {
                return Ok(());
            }
            // The owned API guard covers incoming work, including non-streaming
            // requests. Check native activity too before a destructive unload.
            if !load && !sleeping {
                let metrics = request_text(&backend, &query("/metrics", &alias)).await?;
                if native_busy(&metrics)? {
                    return Err(
                        "Wait for this model's current requests to finish before unloading it"
                            .into(),
                    );
                }
            }
            if load {
                let profile = settings
                    .model_profiles
                    .iter()
                    .find(|profile| profile.api_alias == alias)
                    .unwrap();
                load_profile(&api, &backend, profile, &settings, sleeping).await?;
            } else {
                unload(&backend, &alias).await?;
            }
            Ok(())
        })
    })
    .await
    .map_err(|_| "The model control worker stopped".to_owned())?
}
fn auto_load(
    profile: &crate::settings::ModelProfile,
    settings: &crate::settings::Settings,
) -> bool {
    profile.context_size.unwrap_or(settings.context_size) == crate::settings::AUTO_CONTEXT
        && profile
            .gpu_layers
            .as_deref()
            .unwrap_or(&settings.gpu_layers)
            == "auto"
        && crate::library::profile_memory_fit_enabled(profile, settings)
}
async fn wait_ready(
    backend: &str,
    alias: &str,
    deadline: tokio::time::Instant,
) -> Result<bool, String> {
    loop {
        let catalog = request(backend, "/models", None).await?;
        let row = rows(&catalog)?
            .iter()
            .find(|row| row["id"] == alias)
            .ok_or("The model disappeared during loading")?;
        let status = row
            .pointer("/status/value")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if status == "loaded" {
            return Ok(true);
        }
        if row.pointer("/status/failed") == Some(&Value::Bool(true)) {
            return Ok(false);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("The model is still loading. Its current status remains visible in the control panel.".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
async fn evict_idle_peers(
    api: &model_api::ApiServer,
    backend: &str,
    alias: &str,
) -> Result<usize, String> {
    let catalog = request(backend, "/models", None).await?;
    let activity = api.activity_snapshot();
    let mut peers = rows(&catalog)?
        .iter()
        .filter(|row| {
            row["id"] != alias
                && row.pointer("/status/value").and_then(Value::as_str) == Some("loaded")
        })
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    peers.sort_by_key(|peer| {
        activity["lastRequestFinishedAt"][peer]
            .as_str()
            .unwrap_or("")
            .to_owned()
    });
    let mut freed = 0;
    for peer in peers {
        // Re-check admission under its lock; a peer that became active since
        // /models was sampled is never selected as an eviction victim.
        let Ok(_guard) = api.begin_model_action(&peer) else {
            continue;
        };
        let Ok(metrics) = request_text(backend, &query("/metrics", &peer)).await else {
            continue;
        };
        if native_busy(&metrics) != Ok(false) {
            continue;
        }
        let Ok(props) = request(backend, &query("/props", &peer), None).await else {
            continue;
        };
        if props["is_sleeping"] == true {
            continue;
        }
        unload(backend, &peer).await?;
        freed += 1;
    }
    Ok(freed)
}
async fn load_profile(
    api: &model_api::ApiServer,
    backend: &str,
    profile: &crate::settings::ModelProfile,
    settings: &crate::settings::Settings,
    sleeping: bool,
) -> Result<(), String> {
    let alias = &profile.api_alias;
    let since = chrono::Utc::now();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    if sleeping {
        request(backend, &query("/slots", alias), None).await?;
    } else {
        request(backend, "/models/load", Some(json!({"model":alias}))).await?;
    }
    if wait_ready(backend, alias, deadline).await? {
        api.mark_model_ready(alias);
        return Ok(());
    }
    // A retry is allowed only before any generation, for a current correlated
    // allocation failure and fully automatic context/placement. Unknown or
    // malformed-model failures are never retried or rewritten as memory errors.
    let diagnosis_deadline = tokio::time::Instant::now() + Duration::from_millis(150);
    let reason = loop {
        let reason = api.model_load_failure(alias, since);
        if reason.is_some() || tokio::time::Instant::now() >= diagnosis_deadline {
            break reason;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    if auto_load(profile, settings)
        && reason.is_some_and(|reason| reason.kind == "insufficient_memory")
    {
        let freed = evict_idle_peers(api, backend, alias).await?;
        if freed > 0 {
            api.record_model_control(format!("Released {freed} idle model(s) after an allocation failure; retrying {alias} once with automatic fitting"));
            request(backend, "/models/load", Some(json!({"model":alias}))).await?;
            if wait_ready(backend, alias, deadline).await? {
                api.mark_model_ready(alias);
                return Ok(());
            }
        }
    }
    Err("The model failed to load. Check the runtime log in Home for details.".into())
}
async fn request_text(backend: &str, path: &str) -> Result<String, String> {
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| e.to_string())?
        .get(format!("{backend}{path}"))
        .send()
        .await
        .map_err(|_| "Cannot verify whether the model is idle")?;
    if !response.status().is_success() {
        return Err("Cannot verify whether the model is idle".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Cannot read model activity")?
    {
        if bytes.len().saturating_add(chunk.len()) > 1024 * 1024 {
            return Err("Model activity response exceeded its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "Invalid model activity".into())
}
fn native_busy(metrics: &str) -> Result<bool, String> {
    let mut processing = None;
    let mut deferred = None;
    for line in metrics.lines().filter(|line| !line.starts_with('#')) {
        let mut fields = line.split_whitespace();
        let name = fields.next().unwrap_or("").split('{').next().unwrap_or("");
        let value = fields
            .next()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0);
        match name {
            "llamacpp:requests_processing" => processing = value,
            "llamacpp:requests_deferred" => deferred = value,
            _ => {}
        }
    }
    Ok(
        processing.ok_or("Cannot verify whether the model is idle")? > 0.0
            || deferred.ok_or("Cannot verify whether the model is idle")? > 0.0,
    )
}

#[tauri::command]
pub(crate) async fn provider_models(state: State<'_, CoreState>) -> Result<Value, String> {
    if let Some(result) = service::forward(&state.data_dir, "provider_models", json!({})).await {
        return result;
    }
    models(state.inner()).await
}
#[tauri::command]
pub(crate) async fn load_provider_model(
    state: State<'_, CoreState>,
    alias: String,
) -> Result<(), String> {
    change_forwarded(state.inner().clone(), alias, true).await
}
#[tauri::command]
pub(crate) async fn unload_provider_model(
    state: State<'_, CoreState>,
    alias: String,
) -> Result<(), String> {
    change_forwarded(state.inner().clone(), alias, false).await
}
pub(crate) async fn change_forwarded(
    core: CoreState,
    alias: String,
    load: bool,
) -> Result<(), String> {
    if let Some(result) = service::forward(
        &core.data_dir,
        if load {
            "load_provider_model"
        } else {
            "unload_provider_model"
        },
        json!({"alias":alias}),
    )
    .await
    {
        return result;
    }
    change(core, alias, load).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_or_invalid_native_activity_is_not_assumed_idle() {
        for text in [
            "",
            "llamacpp:requests_processing 0",
            "llamacpp:requests_processing NaN\nllamacpp:requests_deferred 0",
        ] {
            assert!(native_busy(text).is_err());
        }
        assert!(
            !native_busy("llamacpp:requests_processing 0\nllamacpp:requests_deferred 0").unwrap()
        );
        assert!(
            native_busy("llamacpp:requests_processing 1\nllamacpp:requests_deferred 0").unwrap()
        );
    }

    #[tokio::test]
    async fn image_memory_handoff_skips_native_work_and_waits_for_actual_release() {
        use axum::{extract::Query, routing::{get, post}, Json, Router};
        use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};

        let released = Arc::new(AtomicBool::new(false));
        let acknowledged = Arc::new(tokio::sync::Notify::new());
        let finish_release = Arc::new(tokio::sync::Notify::new());
        let unloads = Arc::new(Mutex::new(Vec::<String>::new()));
        let catalog_state = released.clone();
        let unloaded = unloads.clone();
        let ack = acknowledged.clone();
        let finish = finish_release.clone();
        let native_release = released.clone();
        let app = Router::new()
            .route("/models", get(move || { let released = catalog_state.clone(); async move {
                Json(json!({"data":[
                    {"id":"busy","status":{"value":"loaded"}},
                    {"id":"deferred","status":{"value":"loaded"}},
                    {"id":"chat","status":{"value":if released.load(Ordering::SeqCst){"unloaded"}else{"loaded"}}}
                ]}))
            }}))
            .route("/metrics", get(|Query(query): Query<BTreeMap<String,String>>| async move {
                assert_eq!(query.get("autoload").map(String::as_str), Some("false"));
                match query.get("model").map(String::as_str).unwrap() {
                    "busy" => "llamacpp:requests_processing 1\nllamacpp:requests_deferred 0",
                    "deferred" => "llamacpp:requests_processing 0\nllamacpp:requests_deferred 1",
                    "chat" => "llamacpp:requests_processing 0\nllamacpp:requests_deferred 0",
                    alias => panic!("unexpected activity request for {alias}"),
                }
            }))
            .route("/models/unload", post(move |Json(body): Json<Value>| {
                let unloaded = unloaded.clone(); let ack = ack.clone();
                let finish = finish.clone(); let released = native_release.clone();
                async move {
                    unloaded.lock().unwrap().push(body["model"].as_str().unwrap().to_owned());
                    tokio::spawn(async move {
                        finish.notified().await;
                        released.store(true, Ordering::SeqCst);
                    });
                    ack.notify_one();
                    Json(json!({"success":true}))
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let api = model_api::ApiServer::start_empty(std::net::TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let image = api.admit_image().unwrap();
        let endpoint = backend.clone();
        let mut handoff = tokio::spawn(async move { release_for_image(&endpoint).await });
        tokio::time::timeout(Duration::from_secs(10), acknowledged.notified()).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(80), &mut handoff).await.is_err(),
            "the unload acknowledgement does not prove native memory was released");
        assert_eq!(*unloads.lock().unwrap(), vec!["chat"]);
        finish_release.notify_one();
        assert!(tokio::time::timeout(Duration::from_secs(10), handoff).await.unwrap().unwrap().unwrap());
        assert!(!release_for_image(&backend).await.unwrap(), "busy and deferred native work must survive the handoff");
        drop(image);
        assert!(api.admit_image().is_ok());
        drop(api);
        native.abort();
        let _ = native.await;
    }

    #[tokio::test]
    async fn image_memory_handoff_does_not_guess_when_native_activity_is_unavailable() {
        use axum::{routing::{get, post}, Json, Router};
        use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};

        let unloads = Arc::new(AtomicUsize::new(0));
        let unloaded = unloads.clone();
        let app = Router::new()
            .route("/models", get(|| async { Json(json!({"data":[{"id":"chat","status":{"value":"loaded"}}]})) }))
            .route("/metrics", get(|| async { "llamacpp:requests_processing 0" }))
            .route("/models/unload", post(move || { let unloaded = unloaded.clone(); async move {
                unloaded.fetch_add(1, Ordering::SeqCst);
                Json(json!({"success":true}))
            }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        assert!(release_for_image(&backend).await.unwrap_err().contains("verify whether the model is idle"));
        assert_eq!(unloads.load(Ordering::SeqCst), 0);
        native.abort();
        let _ = native.await;
    }

    #[tokio::test]
    async fn allocation_retry_is_pre_inference_bounded_and_only_evicts_confirmed_idle_peers() {
        use axum::{
            routing::{get, post},
            Json, Router,
        };
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc, Mutex,
        };
        for mode in [
            "retry",
            "delayed-peer",
            "fixed-context",
            "fitting-off",
            "unknown",
            "busy-peer",
            "stale",
            "second-failure",
        ] {
            let loads = Arc::new(AtomicUsize::new(0));
            let unloads = Arc::new(AtomicUsize::new(0));
            let peer = Arc::new(AtomicBool::new(true));
            let logs = Arc::new(Mutex::new(std::collections::VecDeque::new()));
            let loaded = loads.clone();
            let resident = peer.clone();
            let requested = loads.clone();
            let retry_peer = peer.clone();
            let events = logs.clone();
            let freed = unloads.clone();
            let released = peer.clone();
            let app=Router::new()
                .route("/models",get(move||{let loaded=loaded.clone();let resident=resident.clone();async move{
                    let count=loaded.load(Ordering::SeqCst);let success=count>=2&&mode!="second-failure";
                    Json(json!({"data":[{"id":"target","status":{"value":if success{"loaded"}else{"unloaded"},"failed":count>0&&!success}},
                        {"id":"peer","status":{"value":if resident.load(Ordering::SeqCst){"loaded"}else{"unloaded"}}}]}))
                }}))
                .route("/models/load",post(move|Json(body):Json<Value>|{let requested=requested.clone();let events=events.clone();let retry_peer=retry_peer.clone();async move{
                    assert_eq!(body["model"],"target");let count=requested.fetch_add(1,Ordering::SeqCst)+1;
                    if mode=="delayed-peer"&&count==2{assert!(!retry_peer.load(Ordering::SeqCst),"retry started before peer memory release");}
                    let time=if mode=="stale"{chrono::Utc::now()-chrono::Duration::minutes(1)}else{chrono::Utc::now()};
                    let mut logs=events.lock().unwrap();
                    logs.push_back(crate::runner::LogEntry{timestamp:time.to_rfc3339(),level:"info".into(),message:format!("spawning server instance with name=target on port {}",9000+count)});
                    logs.push_back(crate::runner::LogEntry{timestamp:time.to_rfc3339(),level:"error".into(),message:format!("[{}] {}",9000+count,if mode=="unknown"{"unexpected model failure"}else{"CUDA error: out of memory"})});
                    Json(json!({"success":true}))
                }}))
                .route("/models/unload",post(move|Json(body):Json<Value>|{let freed=freed.clone();let released=released.clone();async move{
                    assert_eq!(body["model"],"peer");freed.fetch_add(1,Ordering::SeqCst);
                    if mode=="delayed-peer"{tokio::spawn(async move{tokio::time::sleep(Duration::from_millis(180)).await;released.store(false,Ordering::SeqCst);});}else{released.store(false,Ordering::SeqCst);}Json(json!({"success":true}))
                }}))
                .route("/metrics",get(move||async move{format!("llamacpp:requests_processing {}\nllamacpp:requests_deferred 0",if mode=="busy-peer"{1}else{0})}))
                .route("/props",get(||async{Json(json!({"is_sleeping":false}))}));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", listener.local_addr().unwrap());
            let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let api = model_api::ApiServer::start_empty(
                std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
            )
            .unwrap();
            api.set_runtime_logs(logs.clone());
            let settings = crate::settings::Settings {
                context_size: if mode == "fixed-context" {
                    4096
                } else {
                    crate::settings::AUTO_CONTEXT
                },
                gpu_layers: "auto".into(),
                ..Default::default()
            };
            let profile = crate::settings::ModelProfile {
                api_alias: "target".into(),
                fit: Some(if mode == "fitting-off" {
                    "off".into()
                } else {
                    "auto".into()
                }),
                ..Default::default()
            };
            let result = load_profile(&api, &backend, &profile, &settings, false).await;
            let retry = matches!(mode, "retry" | "delayed-peer" | "second-failure");
            assert_eq!(
                loads.load(Ordering::SeqCst),
                if retry { 2 } else { 1 },
                "{mode}: {result:?}"
            );
            assert_eq!(unloads.load(Ordering::SeqCst), usize::from(retry), "{mode}");
            assert_eq!(
                result.is_ok(),
                matches!(mode, "retry" | "delayed-peer"),
                "{mode}: {result:?}"
            );
            drop(api);
            native.abort();
            let _ = native.await;
        }
    }

    #[tokio::test]
    async fn manual_unload_does_not_finish_on_acknowledgement_before_native_release() {
        use axum::{
            routing::{get, post},
            Json, Router,
        };
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let released = Arc::new(AtomicBool::new(false));
        let state = released.clone();
        let observed = Arc::new(tokio::sync::Notify::new());
        let sampled = observed.clone();
        let app = Router::new()
            .route(
                "/models",
                get(move || {
                    let state = state.clone();
                    let sampled = sampled.clone();
                    async move {
                        let status = if state.load(Ordering::SeqCst) {
                            "unloaded"
                        } else {
                            "loaded"
                        };
                        sampled.notify_one();
                        Json(json!({"data":[{"id":"model","status":{"value":status}}]}))
                    }
                }),
            )
            .route(
                "/models/unload",
                post(move |Json(body): Json<Value>| async move {
                    assert_eq!(body["model"], "model");
                    Json(json!({"success":true}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut operation = tokio::spawn(async move { unload(&backend, "model").await });
        tokio::time::timeout(Duration::from_secs(5), observed.notified())
            .await
            .expect("unload acknowledgement must be followed by a state check");
        assert!(!operation.is_finished());
        released.store(true, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(2), &mut operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        native.abort();
        let _ = native.await;
    }

    #[tokio::test]
    #[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
    async fn real_model_control_loads_two_profiles_and_unloads_only_the_selected_one() {
        async fn wait_for_catalog(core: &CoreState) -> Value {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            loop {
                match models(core).await {
                    Ok(catalog) => return catalog,
                    Err(error) => assert!(tokio::time::Instant::now() < deadline, "{error}"),
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        let model = std::path::PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
            .canonicalize()
            .unwrap();
        let root =
            std::env::temp_dir().join(format!("hstudio-model-control-{}", uuid::Uuid::new_v4()));
        let data = root.clone();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root);
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = crate::settings::Settings {
            api_port: port,
            context_size: 1024,
            gpu_layers: "0".into(),
            device: "none".into(),
            max_loaded_models: 2,
            model_idle_timeout_seconds: 0,
            memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
            download_directory: data.join("downloads").to_string_lossy().into(),
            model_directories: vec![model.parent().unwrap().to_string_lossy().into()],
            model_profiles: ["first", "second"]
                .into_iter()
                .map(|alias| crate::settings::ModelProfile {
                    id: alias.into(),
                    api_alias: alias.into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        crate::settings::save(&data.join("settings.json"), &settings).unwrap();
        let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
            });
        let core = CoreState::new(data, resources).unwrap();
        core.start_runner().unwrap();
        let initial = wait_for_catalog(&core).await;
        assert!(initial["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|model| model["state"] == "unloaded"));
        change(core.clone(), "first".into(), true).await.unwrap();
        change(core.clone(), "second".into(), true).await.unwrap();
        let loaded = models(&core).await.unwrap();
        assert!(
            loaded["models"]
                .as_array()
                .unwrap()
                .iter()
                .all(|model| model["state"] == "loaded"),
            "{loaded}"
        );
        let base = core.endpoint().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        for alias in ["first", "second"] {
            let result:Value=client.post(format!("{base}/v1/chat/completions")).json(&json!({"model":alias,"messages":[{"role":"user","content":"Say hello."}],"max_tokens":2,"stream":false})).send().await.unwrap().json().await.unwrap();
            assert!(
                result["choices"][0]["message"]["content"].is_string(),
                "{result}"
            );
        }
        let (_, backend) = control(&core).unwrap();
        let mut expected_tokens = 0.0;
        for alias in ["first", "second"] {
            let text = request_text(&backend, &query("/metrics", alias)).await.unwrap();
            expected_tokens += crate::parse_metrics(&text)["totalGeneratedTokens"].as_f64().unwrap();
        }
        assert!(expected_tokens > 0.0);
        let snapshot = core.snapshot().await.unwrap();
        assert_eq!(snapshot["metrics"]["totalGeneratedTokens"].as_f64(),Some(expected_tokens),
            "Dashboard metrics must cover both resident children");
        change(core.clone(), "first".into(), false).await.unwrap();
        let unloaded = models(&core).await.unwrap();
        assert_eq!(unloaded["models"][0]["state"], "unloaded");
        assert_eq!(unloaded["models"][1]["state"], "loaded");
        let mut settings = core.settings_snapshot().unwrap();
        settings.model_idle_timeout_seconds = 1;
        core.persist_settings(settings).unwrap();
        change(core.clone(), "second".into(), true).await.unwrap();
        async fn wait_for_idle_sleep(core: &CoreState) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            loop {
                let state = models(core).await.unwrap();
                if state["models"][1]["state"] == "sleeping" {
                    return;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "Read-only panel polling prevented idle release: {state}"
                );
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
        wait_for_idle_sleep(&core).await;
        change(core.clone(), "second".into(), true).await.unwrap();
        assert_eq!(models(&core).await.unwrap()["models"][1]["state"], "loaded");
        core.stop_runner().unwrap();

        let mut protected = core.settings_snapshot().unwrap();
        protected.context_size = crate::settings::AUTO_CONTEXT;
        protected.memory_protection_mode = crate::settings::MemoryProtectionMode::Balanced;
        core.persist_settings(protected).unwrap();
        core.start_runner().unwrap();
        wait_for_catalog(&core).await;
        let spawn_count = || {
            let runner = core.runner.lock().unwrap();
            let logs = runner.logs.lock().unwrap();
            logs.iter().filter(|entry| {
                entry.message.contains("spawning server instance with name=second")
            }).count()
        };
        change(core.clone(), "second".into(), true).await.unwrap();
        for manual in [true, false] {
            wait_for_idle_sleep(&core).await;
            let previous = spawn_count();
            if manual {
                change(core.clone(), "second".into(), true).await.unwrap();
            } else {
                let response = client.post(format!("{base}/v1/chat/completions"))
                    .json(&json!({"model":"second","messages":[{"role":"user","content":"Say hello."}],"max_tokens":2}))
                    .send().await.unwrap();
                assert_eq!(response.status(), reqwest::StatusCode::OK, "{}", response.text().await.unwrap());
            }
            assert_eq!(spawn_count(), previous + 1, "protected automatic wake must load with a fresh fit target");
        }
        core.stop_runner().unwrap();
    }
}
