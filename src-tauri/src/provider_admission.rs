//! Admission for CPU and unified-memory children sharing physical RAM.
//! Native placement handles dedicated GPU pools. Shared-memory co-residence
//! additionally requires measurable headroom; otherwise only idle peers can
//! be released, while generations already running are allowed to finish.
use super::*;
use crate::settings::Settings;
#[cfg(test)]
use crate::settings::AUTO_CONTEXT;

#[derive(Clone, Default)]
pub(super) struct Policy {
    metal: BTreeSet<String>,
    shared: BTreeSet<String>,
    settings: Option<Settings>,
}
impl Policy {
    pub(super) fn from_settings(settings: &Settings, default_backend: &str) -> Self {
        // Capacity one already serializes residency in the native scheduler.
        // Probing a second child there can itself queue behind its eviction.
        if settings.max_loaded_models <= 1 {
            return Self::default();
        }
        let metal = |device: &str| {
            if device.is_empty() {
                default_backend == "metal"
            } else {
                device.split(',').any(|id| {
                    let id = id.trim().to_ascii_lowercase();
                    id.starts_with("mtl") || id.starts_with("metal")
                })
            }
        };
        let mut result = Self {
            settings: Some(settings.clone()),
            ..Self::default()
        };
        for profile in settings
            .model_profiles
            .iter()
            .filter(|profile| profile.enabled)
        {
            let selected = profile.device.as_deref().unwrap_or(&settings.device);
            let cpu = profile
                .gpu_layers
                .as_deref()
                .unwrap_or(&settings.gpu_layers)
                == "0"
                || selected == "none"
                || selected.is_empty() && default_backend == "cpu";
            let unified = !cpu && metal(selected);
            if cpu || unified {
                result.shared.insert(profile.api_alias.clone());
                if unified {
                    result.metal.insert(profile.api_alias.clone());
                }
            }
        }
        result
    }
    pub(super) fn shared_memory_scheduling(&self) -> bool {
        !self.shared.is_empty()
    }
}
// Use a maximum measurement before loading a child. Auto context has not yet
// been fitted, and a minimum allocation is insufficient proof of co-residence.
fn footprint(memory: &Value, unified: bool) -> Option<u64> {
    let devices = memory["devices"].as_array()?;
    if devices.is_empty() {
        return None;
    }
    devices
        .iter()
        .filter(|device| device["kind"] == "host" || unified && device["kind"] == "device")
        .try_fold(0u64, |sum, device| sum.checked_add(device_usage(device)?))
}
fn device_usage(device: &Value) -> Option<u64> {
    device["model"]
        .as_u64()?
        .checked_add(device["context"].as_u64()?)?
        .checked_add(device["compute"].as_u64()?)
}
fn measured_sharing_fits(
    rows: &[Value],
    alias: &str,
    available: u64,
    process_limit: u64,
    metal_aliases: &BTreeSet<String>,
) -> bool {
    let Some(target) = rows.iter().find(|row| row["id"] == alias) else {
        return false;
    };
    let maximum = &target["memory"]["max"];
    let Some(needed) =
        footprint(maximum, metal_aliases.contains(alias)).filter(|needed| *needed > 0)
    else {
        return false;
    };
    if needed > available {
        return false;
    }
    let mut held_total = 0u64;
    let mut held_devices = BTreeMap::<String, u64>::new();
    for row in rows.iter().filter(|row| {
        row["id"] != alias
            && matches!(
                row.pointer("/status/value").and_then(Value::as_str),
                Some("loaded" | "loading" | "unloading")
            )
    }) {
        if row.pointer("/status/value").and_then(Value::as_str) != Some("loaded") {
            return false;
        }
        let effective = &row["memory"]["effective"];
        let Some(used) = footprint(
            effective,
            row["id"]
                .as_str()
                .is_some_and(|id| metal_aliases.contains(id)),
        ) else {
            return false;
        };
        let Some(total) = held_total.checked_add(used) else {
            return false;
        };
        held_total = total;
        let Some(devices) = effective["devices"].as_array() else {
            return false;
        };
        for device in devices.iter().filter(|device| device["kind"] == "device") {
            let Some(name) = device["name"].as_str() else {
                return false;
            };
            let Some(used) = device_usage(device) else {
                return false;
            };
            let entry = held_devices.entry(name.into()).or_default();
            let Some(total) = entry.checked_add(used) else {
                return false;
            };
            *entry = total;
        }
    }
    if held_total
        .checked_add(needed)
        .is_none_or(|total| total > process_limit)
    {
        return false;
    }
    if !metal_aliases.contains(alias) {
        return true;
    }
    let Some(devices) = maximum["devices"].as_array() else {
        return false;
    };
    let mut checked = false;
    for device in devices.iter().filter(|device| device["kind"] == "device") {
        let (Some(name), Some(total), Some(free), Some(used)) = (
            device["name"].as_str(),
            device["total"].as_u64(),
            device["free"].as_u64(),
            device_usage(device),
        ) else {
            return false;
        };
        if total == 0 {
            return false;
        }
        // Metal reports per-process free capacity; subtract held children as
        // well as the native scheduler's 1 GiB margin before accepting a pair.
        let capacity = free
            .min(total)
            .saturating_sub(held_devices.get(name).copied().unwrap_or(0))
            .saturating_sub(1024 * 1024 * 1024);
        if used > capacity {
            return false;
        }
        checked = true;
    }
    checked
}
fn unrestricted_headroom(total: u64, available: u64) -> Option<(u64, u64)> {
    (total > 0).then_some((available.min(total), total))
}
fn can_share(policy: &Policy, rows: &[Value], alias: &str) -> bool {
    let Some(settings) = policy.settings.as_ref() else {
        return false;
    };
    let capacity = if settings.memory_protection_enabled {
        crate::runner::admission_ram_budget(settings).map(|budget| {
            (
                budget
                    .available_after_reserve_mib
                    .saturating_mul(1024 * 1024),
                budget.process_limit_mib.saturating_mul(1024 * 1024),
            )
        })
    } else {
        // Protection Off retains physical placement checks, without applying
        // the Balanced budget, user limits or a system-memory reserve.
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        unrestricted_headroom(
            system.total_memory(),
            crate::runner::system_available_memory(&system),
        )
    };
    let Some((available, limit)) = capacity else {
        return false;
    };
    measured_sharing_fits(rows, alias, available, limit, &policy.metal)
}
async fn get(client: &reqwest::Client, backend: &str, path: &str) -> Result<Value, String> {
    let mut response = client
        .get(format!("{backend}{path}"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .map_err(|_| "Cannot verify loaded model memory ownership")?;
    if !response.status().is_success() {
        return Err(format!(
            "Cannot verify model memory ownership: {} returned {}",
            path.split('?').next().unwrap_or(path),
            response.status()
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Model ownership response was interrupted")?
    {
        if bytes.len().saturating_add(chunk.len()) > 2 * 1024 * 1024 {
            return Err("Model ownership response exceeded its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid loaded model memory ownership".into())
}
/// A native unload acknowledgement only schedules teardown. Keep the alias
/// excluded until its process/memory ownership is confirmed released.
pub(crate) async fn wait_until_unloaded(
    client: &reqwest::Client,
    backend: &str,
    alias: &str,
    deadline: tokio::time::Instant,
) -> Result<(), String> {
    loop {
        let catalog = get(client, backend, "/models").await?;
        let rows = catalog
            .get("data")
            .or_else(|| catalog.get("models"))
            .and_then(Value::as_array)
            .ok_or("Invalid loaded model catalog")?;
        let row = rows.iter().find(|row| row["id"] == alias);
        if row.is_none() {
            return Err(
                "The model disappeared before its memory release could be confirmed".into(),
            );
        }
        if row
            .and_then(|row| row.pointer("/status/value"))
            .and_then(Value::as_str)
            == Some("unloaded")
        {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("The model is still unloading. Wait for it to release its memory before trying again.".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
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

/// Observe native readiness without waiting for response headers: non-streaming
/// inference may not return headers until generation has completely finished.
pub(super) async fn wait_until_loaded(client: &reqwest::Client, backend: &str, alias: &str) {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Ok(catalog) = get(client, backend, "/models").await {
            if catalog
                .get("data")
                .or_else(|| catalog.get("models"))
                .and_then(Value::as_array)
                .is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row["id"] == alias
                            && row.pointer("/status/value").and_then(Value::as_str)
                                == Some("loaded")
                    })
                })
            {
                return;
            }
        }
    }
}
struct Waiting {
    admission: Arc<Mutex<Admission>>,
    alias: String,
}
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut state) = self.admission.lock() {
            if let Some(count) = state.waiting_load.get_mut(&self.alias) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    state.waiting_load.remove(&self.alias);
                }
            }
        }
    }
}
pub(crate) struct LoadGuard {
    // Remove waiting ownership before unlocking: the next loader must see
    // this request as executing, not as another evictable queued request.
    _waiting: Option<Waiting>,
    _lock: tokio::sync::OwnedMutexGuard<()>,
}
fn idle_action(admission: &Arc<Mutex<Admission>>, alias: &str) -> Result<ModelActionGuard, String> {
    let mut state = admission
        .lock()
        .map_err(|_| "Provider activity unavailable")?;
    if state.updating
        || state.transitions.contains(alias)
        || state.active.contains_key("*")
        || state.active.get(alias).copied().unwrap_or(0)
            > state.waiting_load.get(alias).copied().unwrap_or(0)
    {
        return Err("The other model is still working".into());
    }
    state.transitions.insert(alias.into());
    Ok(ModelActionGuard {
        admission: admission.clone(),
        alias: alias.into(),
    })
}
pub(super) async fn acquire(
    gate: Arc<tokio::sync::Mutex<()>>,
    policy: Arc<std::sync::RwLock<Policy>>,
    admission: Arc<Mutex<Admission>>,
    client: &reqwest::Client,
    backend: &str,
    alias: &str,
    admitted: bool,
) -> Result<Option<LoadGuard>, String> {
    let policy = policy
        .read()
        .map_err(|_| "Model loading policy unavailable")?
        .clone();
    if !policy.shared.contains(alias) {
        return Ok(None);
    }
    // An already-ready request needs no placement lock. Its RequestAdmission
    // is already present, so an explicit idle eviction cannot race this read.
    let catalog = get(client, backend, "/models").await?;
    if catalog
        .get("data")
        .or_else(|| catalog.get("models"))
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row["id"] == alias
                    && row.pointer("/status/value").and_then(Value::as_str) == Some("loaded")
            })
        })
    {
        return Ok(None);
    }
    let waiting = if admitted {
        let mut state = admission
            .lock()
            .map_err(|_| "Provider activity unavailable")?;
        *state.waiting_load.entry(alias.into()).or_default() += 1;
        Some(Waiting {
            admission: admission.clone(),
            alias: alias.into(),
        })
    } else {
        None
    };
    let lock = tokio::time::timeout(Duration::from_secs(120), gate.lock_owned())
        .await
        .map_err(|_| {
            "Another model is still loading. Wait for it to finish before loading this model."
        })?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(
                "Another model is still working. Wait for it to finish before loading this model."
                    .into(),
            );
        }
        let catalog = get(client, backend, "/models").await?;
        let rows = catalog
            .get("data")
            .or_else(|| catalog.get("models"))
            .and_then(Value::as_array)
            .ok_or("Invalid loaded model catalog")?;
        let current = rows
            .iter()
            .find(|row| row["id"] == alias)
            .and_then(|row| row.pointer("/status/value"))
            .and_then(Value::as_str);
        if current == Some("loaded") {
            drop(waiting);
            return Ok(None);
        }
        let peers = rows
            .iter()
            .filter_map(|row| {
                let id = row["id"].as_str()?;
                let state = row.pointer("/status/value")?.as_str()?;
                (id != alias
                    && policy.shared.contains(id)
                    && matches!(state, "loaded" | "loading" | "unloading"))
                .then(|| (id.to_owned(), state.to_owned()))
            })
            .collect::<Vec<_>>();
        if peers.is_empty() || can_share(&policy, rows, alias) {
            return Ok(Some(LoadGuard {
                _lock: lock,
                _waiting: waiting,
            }));
        }
        let mut pending = false;
        let mut evicted = false;
        for (peer, state) in peers {
            if state != "loaded" {
                pending = true;
                continue;
            }
            // Atomic alias exclusion prevents a new request racing the idle
            // check. A busy peer is queued behind, never forcefully unloaded.
            let action = match idle_action(&admission, &peer) {
                Ok(action) => action,
                Err(_) => {
                    pending = true;
                    continue;
                }
            };
            let mut attempt = 0;
            let mut metrics = loop {
                let response = client
                    .get(format!("{backend}{}", query("/metrics", &peer)))
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                    .map_err(|_| "Cannot verify whether the other model is idle")?;
                if response.status().is_success() {
                    break response;
                }
                if matches!(response.status().as_u16(), 404 | 502 | 503) && attempt < 5 {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
                return Err(format!(
                    "Cannot verify whether the other model is idle (HTTP {})",
                    response.status()
                ));
            };
            let mut bytes = Vec::new();
            while let Some(chunk) = metrics
                .chunk()
                .await
                .map_err(|_| "Cannot read model activity")?
            {
                if bytes.len().saturating_add(chunk.len()) > 1024 * 1024 {
                    return Err("Model activity response exceeded its size limit".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            let text = String::from_utf8(bytes).map_err(|_| "Invalid model activity")?;
            let mut active = None;
            let mut deferred = None;
            for line in text.lines().filter(|line| !line.starts_with('#')) {
                let mut words = line.split_whitespace();
                let name = words.next().unwrap_or("").split('{').next().unwrap_or("");
                let value = words
                    .next()
                    .and_then(|word| word.parse::<f64>().ok())
                    .filter(|value| value.is_finite() && *value >= 0.0);
                match name {
                    "llamacpp:requests_processing" => active = value,
                    "llamacpp:requests_deferred" => deferred = value,
                    _ => {}
                }
            }
            let busy = active.ok_or("Cannot verify whether the other model is idle")? > 0.0
                || deferred.ok_or("Cannot verify whether the other model is idle")? > 0.0;
            if busy {
                drop(action);
                pending = true;
                continue;
            }
            let unloaded = client
                .post(format!("{backend}/models/unload"))
                .json(&json!({"model":peer}))
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|_| "The idle model could not release its memory")?;
            if !unloaded.status().is_success() {
                return Err("The idle model could not release its memory".into());
            }
            wait_until_unloaded(
                client,
                backend,
                &peer,
                tokio::time::Instant::now() + Duration::from_secs(30),
            )
            .await?;
            drop(action);
            evicted = true;
        }
        if !pending {
            if !evicted {
                return Ok(Some(LoadGuard {
                    _lock: lock,
                    _waiting: waiting,
                }));
            }
            // Re-read only after confirmed process release. The global loading
            // lock stays held while asynchronous native teardown completes.
            continue;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(
                "Another model is still working. Wait for it to finish before loading this model."
                    .into(),
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    const GIB: u64 = 1024 * 1024 * 1024;
    fn memory(used: u64) -> Value {
        json!({"devices":[{"kind":"device","name":"Metal0","model":used,"context":0,"compute":0,"total":8*GIB,"free":8*GIB}]})
    }
    #[test]
    fn protection_off_placement_uses_physical_headroom_without_balanced_or_user_limits() {
        assert_eq!(
            unrestricted_headroom(16 * GIB, 10 * GIB),
            Some((10 * GIB, 16 * GIB))
        );
        assert_eq!(
            unrestricted_headroom(16 * GIB, 20 * GIB),
            Some((16 * GIB, 16 * GIB))
        );
        assert_eq!(unrestricted_headroom(0, 10 * GIB), None);
        let rows = vec![
            json!({"id":"first","status":{"value":"loaded"},"memory":{"effective":memory(GIB)}}),
            json!({"id":"second","status":{"value":"unloaded"},"memory":{"max":memory(3*GIB)}}),
        ];
        assert!(measured_sharing_fits(
            &rows,
            "second",
            10 * GIB,
            16 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            2 * GIB,
            16 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
    }
    #[test]
    fn co_residence_requires_maximum_new_allocation_effective_peers_and_real_headroom() {
        let mut rows = vec![
            json!({"id":"first","status":{"value":"loaded"},"memory":{"effective":memory(GIB)}}),
            json!({"id":"second","status":{"value":"unloaded"},"memory":{"max":memory(GIB)}}),
        ];
        assert!(measured_sharing_fits(
            &rows,
            "second",
            4 * GIB,
            4 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            GIB - 1,
            4 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            4 * GIB,
            2 * GIB - 1,
            &["first".into(), "second".into()].into_iter().collect()
        ));
        rows[1]["memory"]["max"] = memory(7 * GIB);
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            8 * GIB,
            8 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
        rows[1]["memory"]["max"] = memory(GIB);
        rows[0]["memory"]["effective"] = Value::Null;
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            8 * GIB,
            8 * GIB,
            &["first".into(), "second".into()].into_iter().collect()
        ));
    }
    #[test]
    fn cpu_and_metal_share_ram_while_dedicated_vram_is_not_counted_as_ram() {
        let host =
            |bytes| json!({"kind":"host","name":"CPU","model":bytes,"context":0,"compute":0});
        let cpu = |bytes| json!({"devices":[host(bytes)]});
        let mut rows = vec![
            json!({"id":"first","status":{"value":"loaded"},"memory":{"effective":cpu(GIB)}}),
            json!({"id":"second","status":{"value":"unloaded"},"memory":{"max":cpu(GIB)}}),
        ];
        assert!(measured_sharing_fits(
            &rows,
            "second",
            2 * GIB,
            3 * GIB,
            &BTreeSet::new()
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            GIB - 1,
            3 * GIB,
            &BTreeSet::new()
        ));
        rows[0]["memory"]["effective"] = memory(GIB);
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            3 * GIB,
            2 * GIB - 1,
            &["first".into()].into_iter().collect()
        ));
        let mut dedicated = memory(32 * GIB);
        dedicated["devices"].as_array_mut().unwrap().push(host(GIB));
        rows[0]["memory"]["effective"] = dedicated;
        assert!(measured_sharing_fits(
            &rows,
            "second",
            2 * GIB,
            3 * GIB,
            &BTreeSet::new()
        ));
        let settings = Settings {
            model_profiles: vec![
                crate::settings::ModelProfile {
                    api_alias: "default".into(),
                    ..Default::default()
                },
                crate::settings::ModelProfile {
                    api_alias: "explicit".into(),
                    device: Some("none".into()),
                    ..Default::default()
                },
                crate::settings::ModelProfile {
                    api_alias: "zero".into(),
                    device: Some("Vulkan0".into()),
                    gpu_layers: Some("0".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let policy = Policy::from_settings(&settings, "cpu");
        assert_eq!(policy.shared.len(), 3);
        assert!(policy.metal.is_empty());
    }
    struct Fixture {
        backend: String,
        task: tokio::task::JoinHandle<()>,
        unloads: Arc<AtomicUsize>,
        resident: Arc<AtomicBool>,
        defer_unload: Arc<AtomicBool>,
        release_observed: Arc<tokio::sync::Notify>,
        metric_attempts: Arc<AtomicUsize>,
        gate: Arc<tokio::sync::Mutex<()>>,
        policy: Arc<std::sync::RwLock<Policy>>,
        admission: Arc<Mutex<Admission>>,
        client: reqwest::Client,
    }
    impl Fixture {
        async fn new(metal: bool, automatic: bool) -> Self {
            Self::with_metric_startup_errors(metal, automatic, 0).await
        }
        async fn with_metric_startup_errors(metal: bool, automatic: bool, failures: usize) -> Self {
            use axum::{
                routing::{get, post},
                Json, Router,
            };
            let resident = Arc::new(AtomicBool::new(true));
            let state = resident.clone();
            let release_observed = Arc::new(tokio::sync::Notify::new());
            let observed = release_observed.clone();
            let unloads = Arc::new(AtomicUsize::new(0));
            let calls = unloads.clone();
            let catalog_unloads = unloads.clone();
            let released = resident.clone();
            let defer_unload = Arc::new(AtomicBool::new(false));
            let deferred = defer_unload.clone();
            let metric_attempts = Arc::new(AtomicUsize::new(0));
            let measured = metric_attempts.clone();
            let app = Router::new()
                .route(
                    "/models",
                    get(move || {
                        let state = state.clone();
                        let observed = observed.clone();
                        let catalog_unloads = catalog_unloads.clone();
                        async move {
                            let status = if state.load(Ordering::SeqCst) {
                                "loaded"
                            } else {
                                "unloaded"
                            };
                            if catalog_unloads.load(Ordering::SeqCst) > 0 {
                                observed.notify_one();
                            }
                            Json(json!({"data":[
                                {"id":"first","status":{"value":status}},
                                {"id":"second","status":{"value":"unloaded"}}
                            ]}))
                        }
                    }),
                )
                .route(
                    "/props",
                    get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
                )
                .route(
                    "/metrics",
                    get(move || {
                        let measured = measured.clone();
                        async move {
                            if measured.fetch_add(1, Ordering::SeqCst) < failures {
                                (axum::http::StatusCode::SERVICE_UNAVAILABLE, "")
                            } else {
                                (
                                    axum::http::StatusCode::OK,
                                    "llamacpp:requests_processing 0\nllamacpp:requests_deferred 0",
                                )
                            }
                        }
                    }),
                )
                .route(
                    "/models/unload",
                    post(move |Json(body): Json<Value>| {
                        let calls = calls.clone();
                        let released = released.clone();
                        let deferred = deferred.clone();
                        async move {
                            assert_eq!(body["model"], "first");
                            calls.fetch_add(1, Ordering::SeqCst);
                            if !deferred.load(Ordering::SeqCst) {
                                released.store(false, Ordering::SeqCst);
                            }
                            Json(json!({"success":true}))
                        }
                    }),
                );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", listener.local_addr().unwrap());
            let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let settings = Settings {
                memory_protection_enabled: false,
                context_size: if automatic { AUTO_CONTEXT } else { 4096 },
                model_profiles: ["first", "second"]
                    .into_iter()
                    .map(|alias| crate::settings::ModelProfile {
                        api_alias: alias.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            Self {
                backend,
                task,
                unloads,
                resident,
                defer_unload,
                release_observed,
                metric_attempts,
                gate: Arc::new(tokio::sync::Mutex::new(())),
                policy: Arc::new(std::sync::RwLock::new(Policy::from_settings(
                    &settings,
                    if metal { "metal" } else { "vulkan" },
                ))),
                admission: Arc::new(Mutex::new(Admission::default())),
                client: reqwest::Client::builder().no_proxy().build().unwrap(),
            }
        }
        async fn acquire(&self, alias: &str, admitted: bool) -> Result<Option<LoadGuard>, String> {
            acquire(
                self.gate.clone(),
                self.policy.clone(),
                self.admission.clone(),
                &self.client,
                &self.backend,
                alias,
                admitted,
            )
            .await
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    #[test]
    fn one_slot_uses_native_serial_residency_without_additional_child_probes() {
        let settings = Settings {
            max_loaded_models: 1,
            context_size: AUTO_CONTEXT,
            model_profiles: vec![crate::settings::ModelProfile {
                api_alias: "model".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let policy = Policy::from_settings(&settings, "metal");
        assert!(policy.shared.is_empty());
        assert!(!policy.shared_memory_scheduling());
    }
    #[tokio::test]
    async fn unknown_shared_allocations_evict_idle_while_dedicated_keeps_native_residence() {
        for (metal, auto, expected) in [(true, true, 1), (true, false, 1), (false, true, 0)] {
            let fixture = Fixture::new(metal, auto).await;
            let guard = fixture.acquire("second", false).await.unwrap();
            assert_eq!(fixture.unloads.load(Ordering::SeqCst), expected);
            drop(guard);
            assert!(fixture.admission.lock().unwrap().transitions.is_empty());
        }
    }
    #[tokio::test]
    async fn admission_keeps_alias_and_load_exclusion_until_native_teardown_finishes() {
        let fixture = Fixture::new(true, false).await;
        fixture.defer_unload.store(true, Ordering::SeqCst);
        let load = fixture.acquire("second", false);
        tokio::pin!(load);
        tokio::select! {
            result=&mut load=>panic!("load completed before native release: {:?}",result.err()),
            result=tokio::time::timeout(Duration::from_secs(5),fixture.release_observed.notified())=>result.unwrap(),
        }
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 1);
        assert!(fixture
            .admission
            .lock()
            .unwrap()
            .transitions
            .contains("first"));
        assert!(fixture.gate.try_lock().is_err());
        assert!(admit(&fixture.admission, "first".into()).is_err());
        fixture.resident.store(false, Ordering::SeqCst);
        let guard = tokio::time::timeout(Duration::from_secs(2), load)
            .await
            .unwrap()
            .unwrap();
        drop(guard);
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 1);
        assert!(fixture.admission.lock().unwrap().transitions.is_empty());
    }
    #[tokio::test]
    async fn transient_child_startup_status_is_rechecked_before_idle_eviction() {
        let fixture = Fixture::with_metric_startup_errors(true, false, 2).await;
        let guard = fixture.acquire("second", false).await.unwrap();
        drop(guard);
        assert_eq!(fixture.metric_attempts.load(Ordering::SeqCst), 3);
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 1);
    }
    #[tokio::test]
    async fn working_model_is_not_evicted_and_waiting_requests_do_not_deadlock_each_other() {
        let fixture = Fixture::new(true, true).await;
        let working = admit(&fixture.admission, "first".into()).unwrap();
        let future = fixture.acquire("second", false);
        tokio::pin!(future);
        assert!(
            tokio::time::timeout(Duration::from_millis(120), &mut future)
                .await
                .is_err()
        );
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 0);
        drop(working);
        let guard = tokio::time::timeout(Duration::from_secs(3), future)
            .await
            .unwrap()
            .unwrap();
        drop(guard);
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 1);

        let fixture = Fixture::new(true, true).await;
        fixture.resident.store(false, Ordering::SeqCst);
        let held = fixture.gate.clone().lock_owned().await;
        let first = admit(&fixture.admission, "first".into()).unwrap();
        let second = admit(&fixture.admission, "second".into()).unwrap();
        let load_second = fixture.acquire("second", true);
        tokio::pin!(load_second);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut load_second)
                .await
                .is_err()
        );
        let load_first = fixture.acquire("first", true);
        tokio::pin!(load_first);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut load_first)
                .await
                .is_err()
        );
        fixture.resident.store(true, Ordering::SeqCst);
        drop(held);
        let second_guard = tokio::time::timeout(Duration::from_secs(3), load_second)
            .await
            .unwrap()
            .unwrap();
        drop(second_guard);
        let first_guard = tokio::time::timeout(Duration::from_secs(3), load_first)
            .await
            .unwrap()
            .unwrap();
        drop(first_guard);
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 1);
        assert!(fixture.admission.lock().unwrap().waiting_load.is_empty());
        drop(first);
        drop(second);
    }
    #[tokio::test]
    async fn ready_model_does_not_wait_for_another_models_loading_lock() {
        let fixture = Fixture::new(true, true).await;
        let held = fixture.gate.clone().lock_owned().await;
        let request = admit(&fixture.admission, "first".into()).unwrap();
        let result =
            tokio::time::timeout(Duration::from_millis(500), fixture.acquire("first", true))
                .await
                .unwrap()
                .unwrap();
        assert!(result.is_none());
        assert!(fixture.admission.lock().unwrap().waiting_load.is_empty());
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 0);
        drop(request);
        drop(held);
    }
    #[tokio::test]
    async fn cancelled_queued_load_releases_waiting_ownership() {
        let fixture = Fixture::new(true, true).await;
        let held = fixture.gate.clone().lock_owned().await;
        let request = admit(&fixture.admission, "second".into()).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), fixture.acquire("second", true))
                .await
                .is_err()
        );
        assert!(fixture.admission.lock().unwrap().waiting_load.is_empty());
        assert_eq!(fixture.unloads.load(Ordering::SeqCst), 0);
        drop(held);
        drop(request);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nonstreaming_generation_releases_loading_gate_as_soon_as_native_is_ready() {
        use axum::{
            routing::{get, post},
            Json, Router,
        };
        let loaded = Arc::new(AtomicBool::new(false));
        let catalog_loaded = loaded.clone();
        let started = Arc::new(tokio::sync::Notify::new());
        let began = started.clone();
        let release = Arc::new(tokio::sync::Notify::new());
        let finish = release.clone();
        let app=Router::new().route("/models",get(move||{let loaded=catalog_loaded.clone();async move{Json(json!({"data":[
            {"id":"first","status":{"value":if loaded.load(Ordering::SeqCst){"loaded"}else{"unloaded"}},"memory":{"max":memory(1)}},
            {"id":"second","status":{"value":"loaded"},"memory":{"effective":memory(1)}}
        ]}))}})).route("/v1/chat/completions",post(move|Json(body):Json<Value>|{let loaded=loaded.clone();let began=began.clone();let finish=finish.clone();async move{
            if body["model"]=="first"{loaded.store(true,Ordering::SeqCst);began.notify_one();finish.notified().await;}
            Json(json!({"choices":[{"message":{"content":"done"}}]}))
        }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        let native = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let api = ApiServer::start(listener, backend, json!({"data":[]})).unwrap();
        let settings = Settings {
            memory_protection_enabled: false,
            context_size: 4096,
            model_profiles: ["first", "second"]
                .into_iter()
                .map(|alias| crate::settings::ModelProfile {
                    api_alias: alias.into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        api.set_load_policy(&settings, "metal");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let first_client = client.clone();
        let first_endpoint = endpoint.clone();
        let first = tokio::spawn(async move {
            first_client
                .post(format!("{first_endpoint}/v1/chat/completions"))
                .json(&json!({"model":"first","stream":false}))
                .send()
                .await
        });
        tokio::time::timeout(Duration::from_secs(3), started.notified())
            .await
            .unwrap();
        let second = tokio::time::timeout(
            Duration::from_secs(2),
            client
                .post(format!("{endpoint}/v1/chat/completions"))
                .json(&json!({"model":"second","stream":false}))
                .send(),
        )
        .await;
        // Always let the original request close before asserting, including on
        // failure, so the isolated fixture cannot leave a hanging owner.
        release.notify_one();
        let first = first.await.unwrap().unwrap();
        assert_eq!(first.status(), 200);
        assert_eq!(
            second
                .expect("already-ready model was blocked by another generation")
                .unwrap()
                .status(),
            200
        );
        drop(api);
        native.abort();
        let _ = native.await;
    }
}
