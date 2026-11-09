//! Admission for CPU and unified-memory children sharing physical RAM.
//! Native placement handles dedicated GPU pools. Shared-memory co-residence
//! additionally requires measurable headroom; otherwise only idle peers can
//! be released, while generations already running are allowed to finish.
use super::*;
#[path = "provider_load_budget.rs"]
mod load_budget;
use load_budget::VramAdmission;
use crate::settings::Settings;
#[cfg(test)]
use crate::settings::AUTO_CONTEXT;

const INSUFFICIENT_RAM: &str = "Not enough available RAM to load this model safely. Use a smaller model, reduce context or close other applications.";

#[derive(Clone, Default)]
pub(super) struct Policy {
    metal: BTreeSet<String>,
    dedicated: BTreeSet<String>,
    backend: String,
    shared: BTreeSet<String>,
    settings: Option<Settings>,
    pub(super) preset_lock: Arc<Mutex<()>>,
    pub(super) fit: Option<ColdFit>,
}
#[derive(Clone)]
pub(super) struct ColdFit {
    pub(super) path: std::path::PathBuf,
    pub(super) report: Option<crate::runner::runtime_selection::RuntimeDevices>,
    pub(super) auto_device: Option<String>,
}

impl Policy {
    pub(super) fn from_settings(settings: &Settings, default_backend: &str) -> Self {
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
            backend: default_backend.into(),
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
            if !cpu && !unified { result.dedicated.insert(profile.api_alias.clone()); }
            // Dedicated placement can spill host allocations too. Every model
            // participates in fresh RAM admission; only Metal adds GPU bytes.
            if cpu || unified || settings.memory_protection_enabled() {
                result.shared.insert(profile.api_alias.clone());
                if unified {
                    result.metal.insert(profile.api_alias.clone());
                }
            }
        }
        result
    }
    pub(super) fn configure_cold_fit(&mut self, fit: ColdFit) -> Result<(),String> {
        // Persisted selections can be stable PCI / built-in Metal keys rather
        // than current native IDs. Use the same resolution as preset creation
        // for both host-pool classification and fresh fitting targets.
        if let (Some(settings),Some(report))=(&self.settings,&fit.report) {
            let resolved=crate::runner::runtime_selection::resolve_settings_devices(settings,report)?;
            let mut next=Self::from_settings(&resolved,&self.backend);
            next.preset_lock=self.preset_lock.clone();next.fit=Some(fit);*self=next;
        } else {self.fit=Some(fit);}
        Ok(())
    }
    pub(super) fn recovery_enabled(&self) -> bool {
        self.settings.as_ref().is_some_and(Settings::memory_protection_enabled)
    }
    fn refreshes_fit_for(&self, alias: &str) -> bool {
        self.fit.is_some()
            && self.settings.as_ref().is_some_and(|settings| {
                settings.memory_protection_enabled()
                    && settings.model_profiles.iter().any(|profile| {
                        profile.api_alias == alias
                            && crate::library::profile_memory_fit_enabled(profile, settings)
                    })
            })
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
    gpu_margin: u64,
) -> bool {
    let Some(target) = rows.iter().find(|row| row["id"] == alias) else {
        return false;
    };
    let maximum = &target["memory"]["max"];
    let Some(needed) =
        footprint(maximum, metal_aliases.contains(alias))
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
        // Metal reports per-process free capacity; subtract held children and
        // the same mode-aware margin used by native fitting for this pool.
        let capacity = free
            .min(total)
            .saturating_sub(held_devices.get(name).copied().unwrap_or(0))
            .saturating_sub(gpu_margin);
        if used > capacity {
            return false;
        }
        checked = true;
    }
    checked
}
fn unrestricted_headroom(total: u64, available: u64) -> Option<(u64, u64, u64)> {
    (total > 0).then_some((available.min(total), total, total))
}
fn can_share(policy: &Policy, rows: &[Value], alias: &str) -> bool {
    let Some(settings) = policy.settings.as_ref() else {
        return false;
    };
    let capacity = if settings.memory_protection_enabled() {
        crate::runner::admission_ram_budget(settings).map(|budget| {
            (
                budget
                    .available_after_reserve_mib
                    .saturating_mul(1024 * 1024),
                budget.process_limit_mib.saturating_mul(1024 * 1024),
                budget.physical_total_mib.saturating_mul(1024 * 1024),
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
    let Some((available, limit, physical_total)) = capacity else {
        return false;
    };
    // A first-time GPU profile may not have a native host-allocation report
    // yet. Do not invent a footprint or disable the existing native VRAM
    // scheduler; measured host spill is checked whenever reports are available.
    if policy.dedicated.contains(alias) && rows.iter().filter(|row| row["id"] == alias || row.pointer("/status/value").and_then(Value::as_str) == Some("loaded")).any(|row| {
        let field = if row["id"] == alias { "max" } else { "effective" };
        footprint(&row["memory"][field],false).is_none()
    }) { return true; }
    let gpu_margin = (u64::from(settings.memory_unified_device_margin_mib()) * 1024 * 1024).min(physical_total / 4);
    measured_sharing_fits(rows, alias, available, limit, &policy.metal, gpu_margin)
}
pub(super) async fn get(client: &reqwest::Client, backend: &str, path: &str) -> Result<Value, String> {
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
pub(super) enum SleepingModel {
    Read,
    KeepAsleep,
    Wake,
}
pub(super) fn idle_action(admission: &Arc<Mutex<Admission>>, alias: &str) -> Result<ModelActionGuard, String> {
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

async fn refresh_cold_fit(live_policy: Arc<std::sync::RwLock<Policy>>, client: &reqwest::Client, backend: &str, alias: &str) -> Result<bool, String> {
    let lock = live_policy.read().map_err(|_| "Model allocation settings are unavailable")?.preset_lock.clone();
    let (client, backend, alias) = (client.clone(),backend.to_owned(),alias.to_owned());
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let _preset = lock.lock().map_err(|_| "Model allocation settings are unavailable")?;
        // Read settings after acquiring the same exclusion as hot updates.
        let policy = live_policy.read().map_err(|_| "Model allocation settings are unavailable")?.clone();
        let (Some(fit), Some(settings)) = (&policy.fit, &policy.settings) else { return Ok(true); };
        if !settings.memory_protection_enabled() { return Ok(true); }
        let catalog=runtime.block_on(get(&client,&backend,"/models"))?;
        let rows=catalog.get("data").or_else(||catalog.get("models")).and_then(Value::as_array).ok_or("Invalid loaded model catalog")?;
        // A cancelled earlier request can still be completing native teardown.
        // Never rewrite arguments for a child that already owns memory.
        if rows.iter().find(|row|row["id"]==alias).and_then(|row|row.pointer("/status/value")).and_then(Value::as_str)!=Some("unloaded") { return Ok(true); }
        match load_budget::check_cold_load(&policy, rows, &alias) {
            VramAdmission::Fits => {}
            VramAdmission::AwaitingMeasurement | VramAdmission::NeedsIdleRelease(_) => return Ok(false),
            VramAdmission::Reject(error) => return Err(error),
        }
        let has_peers=rows.iter().any(|row|row["id"]!=alias && row["id"].as_str().is_some_and(|id|policy.shared.contains(id)) && matches!(row.pointer("/status/value").and_then(Value::as_str),Some("loaded"|"loading"|"unloading")));
        if has_peers && !can_share(&policy,rows,&alias) { return Ok(false); }
        if !minimum_host_fits(&policy, rows, &alias)? { return Err(INSUFFICIENT_RAM.into()); }
        if !policy.refreshes_fit_for(&alias) { return Ok(true); }
        let old = std::fs::read_to_string(&fit.path).map_err(|_| "The active model preset is unavailable")?;
        let plan = crate::runner::fit_plan::FitMemoryPlan::capture(fit.report.as_ref());
        let desired = plan.apply(settings, fit.auto_device.as_deref(), old.clone());
        // Refresh just this unloaded alias. Other profiles keep their exact
        // native arguments, including draft/batch and their prior fit target.
        let target = desired.split(&format!("[{alias}]\n")).nth(1).and_then(|section| section.lines().take_while(|line| !line.starts_with('[')).find_map(|line| line.strip_prefix("fit-target = ")));
        let Some(target) = target else { return Ok(true); };
        let next = crate::runner::fit_plan::replace_section_value(&old, &alias, "fit-target", target)?;
        if next == old { return Ok(true); }
        crate::runner::catalog_updates::atomic_write(&fit.path,next.as_bytes())?;
        let updated = match runtime.block_on(get(&client, &backend, "/models?reload=1")) {
            Ok(catalog) => catalog,
            Err(error) => {
                crate::runner::catalog_updates::atomic_write(&fit.path, old.as_bytes())?;
                runtime.block_on(get(&client, &backend, "/models?reload=1"))?;
                return Err(error);
            }
        };
        if load_budget::uses_fixed_dedicated_placement(&policy, &alias) {
            if let Some(rows) = updated.get("data").or_else(|| updated.get("models")).and_then(Value::as_array) {
                match load_budget::check_cold_load(&policy, rows, &alias) {
                    VramAdmission::Fits => {}
                    VramAdmission::AwaitingMeasurement | VramAdmission::NeedsIdleRelease(_) => return Ok(false),
                    VramAdmission::Reject(error) => return Err(error),
                }
            }
        }
        Ok(true)
    }).await.map_err(|_| "The automatic model allocation check failed")?
}

/// Native fitting reads current device free memory before the one inference
/// request is forwarded. Host admission additionally checks
/// the minimum host footprint so GPU spill cannot bypass physical RAM safety.
fn minimum_host_fits(policy: &Policy, rows: &[Value], alias: &str) -> Result<bool, String> {
    let Some(settings) = policy.settings.as_ref().filter(|s| s.memory_protection_enabled()) else {
        return Ok(true);
    };
    let budget = crate::runner::admission_ram_budget(settings).ok_or(INSUFFICIENT_RAM)?;
    let row = rows.iter().find(|r| r["id"] == alias).ok_or(INSUFFICIENT_RAM)?;
    let memory = row.pointer("/memory/min").filter(|value| !value.is_null())
        .or_else(|| row.pointer("/memory/max"));
    let Some(needed) = memory.and_then(|m| footprint(m, policy.metal.contains(alias))) else {
        return Ok(true);
    };
    let available = budget.available_after_reserve_mib.saturating_mul(1024 * 1024);
    let limit = budget.process_limit_mib.saturating_mul(1024 * 1024);
    // Even releasing every peer cannot make this allocation fit the process budget.
    if needed > limit {
        return Err(INSUFFICIENT_RAM.into());
    }
    Ok(needed <= available)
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
    acquire_with_status(gate, policy, admission, client, backend, alias, admitted, SleepingModel::Wake)
        .await.map(|(guard, _)| guard)
}

pub(super) async fn acquire_with_status(
    gate: Arc<tokio::sync::Mutex<()>>,
    policy: Arc<std::sync::RwLock<Policy>>,
    admission: Arc<Mutex<Admission>>,
    client: &reqwest::Client,
    backend: &str,
    alias: &str,
    admitted: bool,
    sleeping_model: SleepingModel,
) -> Result<(Option<LoadGuard>, bool), String> {
    let live_policy = policy.clone();
    let policy = policy
        .read()
        .map_err(|_| "Model loading policy unavailable")?
        .clone();
    if !policy.shared.contains(alias) {
        return Ok((None, false));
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
        return Ok((None, true));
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
    let mut measuring = false;
    let mut last_peer_eviction = None;
    loop {
        if tokio::time::Instant::now() >= deadline {
            if measuring {
                return Err("The provider could not finish estimating this model's memory requirements.".into());
            }
            return Err(
                "Another model is still working. Wait for it to finish before loading this model."
                    .into(),
            );
        }
        let catalog = get(client, backend, "/models").await?;
        let policy=live_policy.read().map_err(|_|"Model loading policy unavailable")?.clone();
        let rows = catalog
            .get("data")
            .or_else(|| catalog.get("models"))
            .and_then(Value::as_array)
            .ok_or("Invalid loaded model catalog")?;
        let transitioning = {
            let state = admission.lock().map_err(|_| "Provider activity unavailable")?;
            if state.recovering_model(alias) {
                return Err(runtime_oom::RECOVERING.into());
            }
            admitted && state.transitions.contains(alias)
        };
        if transitioning {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        let current = rows
            .iter()
            .find(|row| row["id"] == alias)
            .and_then(|row| row.pointer("/status/value"))
            .and_then(Value::as_str);
        let sleeping = current == Some("sleeping");
        if current == Some("loaded") || sleeping && (!policy.recovery_enabled() || matches!(sleeping_model, SleepingModel::Read)) {
            drop(waiting);
            return Ok((None, current == Some("loaded")));
        }
        if sleeping && matches!(sleeping_model, SleepingModel::KeepAsleep) {
            return Err("The model is sleeping. Enable autoload or load it manually before retrying.".into());
        }
        if matches!(current,Some("loading"|"unloading")) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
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
        measuring = false;
        let vram_peers = match load_budget::check_cold_load(&policy, rows, alias) {
            VramAdmission::Fits => None,
            VramAdmission::AwaitingMeasurement => {
                measuring = true;
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            VramAdmission::NeedsIdleRelease(aliases) => Some(aliases),
            VramAdmission::Reject(_) if last_peer_eviction.is_some_and(
                |time: tokio::time::Instant| time.elapsed() < Duration::from_millis(2100)
            ) => {
                // Some GPU counters are cached for two seconds after teardown.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            VramAdmission::Reject(error) => return Err(error),
        };
        let minimum_fits = minimum_host_fits(&policy, rows, alias)?;
        if !minimum_fits && peers.is_empty() {
            return Err(INSUFFICIENT_RAM.into());
        }
        let host_allows = minimum_fits && (peers.is_empty() || can_share(&policy, rows, alias));
        if host_allows && vram_peers.is_none() {
            if sleeping && policy.refreshes_fit_for(alias) {
                // Waking would allocate the model again with the sleeping
                // child's old arguments. End that idle child before updating
                // its fit target. Fixed profiles can wake with the validated
                // allocation, preserving the native idle/wake path.
                let Ok(_action) = idle_action(&admission, alias) else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let latest = get(client, backend, "/models").await?;
                let still_sleeping = latest
                    .get("data")
                    .or_else(|| latest.get("models"))
                    .and_then(Value::as_array)
                    .is_some_and(|rows| rows.iter().any(|row| {
                        row["id"] == alias
                            && row.pointer("/status/value").and_then(Value::as_str) == Some("sleeping")
                    }));
                if still_sleeping {
                    unload_idle_model(client, backend, alias).await?;
                }
                continue;
            }
            if !refresh_cold_fit(live_policy.clone(), client, backend, alias).await? { continue; }
            return Ok((Some(LoadGuard {
                _lock: lock,
                _waiting: waiting,
            }), false));
        }
        let mut evicted = false;
        for (peer, state) in peers {
            if state != "loaded" || host_allows && vram_peers.as_ref().is_some_and(|aliases| !aliases.contains(&peer)) {
                continue;
            }
            // Atomic alias exclusion prevents a new request racing the idle
            // check. A busy peer is queued behind, never forcefully unloaded.
            let Ok(action) = idle_action(&admission, &peer) else { continue; };
            if native_model_busy(client, backend, &peer).await? {
                continue;
            }
            unload_idle_model(client, backend, &peer).await?;
            last_peer_eviction = Some(tokio::time::Instant::now());
            drop(action);
            evicted = true;
            break;
        }
        if evicted {
            // Check the budget again after each confirmed native teardown.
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

pub(super) async fn native_model_busy(client: &reqwest::Client, backend: &str, alias: &str) -> Result<bool, String> {
    let mut attempt = 0;
    let mut metrics = loop {
        let response = client
            .get(format!("{backend}{}", query("/metrics", alias)))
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
    Ok(active.ok_or("Cannot verify whether the other model is idle")? > 0.0
        || deferred.ok_or("Cannot verify whether the other model is idle")? > 0.0)
}

pub(super) async fn unload_idle_model(client: &reqwest::Client, backend: &str, alias: &str) -> Result<(), String> {
    let unloaded = client
        .post(format!("{backend}/models/unload"))
        .json(&json!({"model":alias}))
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
        alias,
        tokio::time::Instant::now() + Duration::from_secs(30),
    )
    .await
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
            Some((10 * GIB, 16 * GIB, 16 * GIB))
        );
        assert_eq!(
            unrestricted_headroom(16 * GIB, 20 * GIB),
            Some((16 * GIB, 16 * GIB, 16 * GIB))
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
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            2 * GIB,
            16 * GIB,
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
    }
    #[test]
    fn metal_co_residence_uses_profile_margin_and_ignores_custom_dedicated_reserves() {
        let rows = vec![
            json!({"id":"first","status":{"value":"loaded"},"memory":{"effective":memory(GIB)}}),
            json!({"id":"second","status":{"value":"unloaded"},"memory":{"max":memory(7*GIB)}}),
        ];
        let aliases = ["first".into(), "second".into()].into_iter().collect();
        let margin = |mode| u64::from(Settings {memory_protection_mode:mode, vram_reserve_mib:8192, ..Default::default()}.memory_unified_device_margin_mib()) * 1024 * 1024;
        assert!(measured_sharing_fits(&rows, "second", 16*GIB, 16*GIB, &aliases, margin(crate::settings::MemoryProtectionMode::Relaxed)));
        for mode in [crate::settings::MemoryProtectionMode::Balanced, crate::settings::MemoryProtectionMode::Strict,
            crate::settings::MemoryProtectionMode::Custom, crate::settings::MemoryProtectionMode::Off] {
            assert!(!measured_sharing_fits(&rows, "second", 16*GIB, 16*GIB, &aliases, margin(mode)));
        }
        assert_eq!(margin(crate::settings::MemoryProtectionMode::Custom), GIB);
    }
    #[test]
    fn metal_admission_caps_strict_margin_against_physical_ram_not_working_set() {
        let physical_total = 8 * GIB;
        let settings = Settings {memory_protection_mode:crate::settings::MemoryProtectionMode::Strict, ..Default::default()};
        let margin = (u64::from(settings.memory_unified_device_margin_mib()) * 1024 * 1024).min(physical_total / 4);
        assert_eq!(margin, 2 * GIB);
        let mut candidate = memory(3 * GIB + GIB / 4);
        candidate["devices"][0]["total"] = json!(6 * GIB);
        candidate["devices"][0]["free"] = json!(6 * GIB);
        let mut held = memory(GIB);
        held["devices"][0]["total"] = json!(6 * GIB);
        held["devices"][0]["free"] = json!(6 * GIB);
        let rows = vec![
            json!({"id":"first","status":{"value":"loaded"},"memory":{"effective":held}}),
            json!({"id":"second","status":{"value":"unloaded"},"memory":{"max":candidate}}),
        ];
        let aliases = ["first".into(),"second".into()].into_iter().collect();
        assert!(!measured_sharing_fits(&rows,"second",8*GIB,8*GIB,&aliases,margin));
        assert!(measured_sharing_fits(&rows,"second",8*GIB,8*GIB,&aliases,6*GIB/4),
            "Recapping to Metal's working-set quarter would admit the wrong model pair");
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
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            GIB - 1,
            4 * GIB,
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            4 * GIB,
            2 * GIB - 1,
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
        rows[1]["memory"]["max"] = memory(7 * GIB);
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            8 * GIB,
            8 * GIB,
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
        ));
        rows[1]["memory"]["max"] = memory(GIB);
        rows[0]["memory"]["effective"] = Value::Null;
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            8 * GIB,
            8 * GIB,
            &["first".into(), "second".into()].into_iter().collect(),
            GIB,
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
            &BTreeSet::new(),
            GIB,
        ));
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            GIB - 1,
            3 * GIB,
            &BTreeSet::new(),
            GIB,
        ));
        rows[0]["memory"]["effective"] = memory(GIB);
        assert!(!measured_sharing_fits(
            &rows,
            "second",
            3 * GIB,
            2 * GIB - 1,
            &["first".into()].into_iter().collect(),
            GIB,
        ));
        let mut dedicated = memory(32 * GIB);
        dedicated["devices"].as_array_mut().unwrap().push(host(GIB));
        rows[0]["memory"]["effective"] = dedicated;
        assert!(measured_sharing_fits(
            &rows,
            "second",
            2 * GIB,
            3 * GIB,
            &BTreeSet::new(),
            GIB,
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
                memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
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
    fn cold_fitting_resolves_saved_device_identities_before_looking_up_capacity() {
        let settings=Settings {device:"MTL0".into(),device_identities:vec!["metal:built-in:Test".into()],model_profiles:vec![crate::settings::ModelProfile{api_alias:"model".into(),..Default::default()}],..Default::default()};
        let report=serde_json::from_value(json!({"devices":[{"id":"MTL1","name":"Test","backend":"metal","memoryKind":"unified","identity":"metal:built-in:Test"}],"warning":null,"recommended":{"backend":"metal","deviceIds":["MTL1"],"name":"Metal"},"capabilities":{"vulkanMemoryWorkaround":false,"cudaLargerLaunchQueues":false}})).unwrap();
        let mut policy=Policy::from_settings(&settings,"metal");policy.configure_cold_fit(ColdFit{path:std::env::temp_dir().join("not-opened.ini"),report:Some(report),auto_device:Some("MTL1".into())}).unwrap();
        assert_eq!(policy.settings.as_ref().unwrap().device,"MTL1");assert!(policy.metal.contains("model"));
    }

    #[tokio::test]
    async fn sleeping_profiles_obey_load_budgets_without_touching_passive_telemetry() {
        use axum::{routing::{get, post}, Json, Router};
        use crate::settings::{MemoryProtectionMode, ModelProfile};

        let native_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = format!("http://{}", native_listener.local_addr().unwrap());
        let loads = Arc::new(AtomicUsize::new(0));
        let posted = loads.clone();
        let app = Router::new()
            .route("/models", get(|| async {
                let estimate = json!({"devices":[{"kind":"host","name":"CPU","model":2*GIB,"context":0,"compute":0}]});
                Json(json!({"data":[{"id":"model","status":{"value":"sleeping"},"memory":{"min":estimate}}]}))
            }))
            .route("/props", get(|| async { Json(json!({"is_sleeping":true})) }))
            .route("/v1/chat/completions", post(move || {
                posted.fetch_add(1, Ordering::SeqCst);
                async { Json(json!({"ok":true})) }
            }));
        let native = tokio::spawn(async move { axum::serve(native_listener, app).await.unwrap() });

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let api = ApiServer::start(listener, backend.clone(), json!({"data":[{"id":"model"}]})).unwrap();
        let mut settings = Settings {
            memory_protection_mode: MemoryProtectionMode::Custom,
            runner_memory_limit_mib: 1024,
            model_profiles: vec![ModelProfile { api_alias:"model".into(), ..Default::default() }],
            ..Default::default()
        };
        api.set_load_policy(&settings, "cpu");

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let props = client.get(format!("{endpoint}/props?model=model")).send().await.unwrap();
        assert_eq!(props.status(), StatusCode::OK);
        let passive = client.post(format!("{endpoint}/v1/chat/completions/input_tokens?autoload=false"))
            .json(&json!({"model":"model","messages":[]}))
            .send().await.unwrap();
        assert_eq!(passive.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(passive.text().await.unwrap().contains("The model is sleeping"));
        let send = || client.post(format!("{endpoint}/v1/chat/completions"))
            .json(&json!({"model":"model","messages":[]}))
            .send();
        let result = send().await.unwrap();
        assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(result.text().await.unwrap().contains(INSUFFICIENT_RAM));
        let manual = api.acquire_model_load(&backend, "model").await.err();
        assert_eq!(manual.as_deref(), Some(INSUFFICIENT_RAM));
        assert_eq!(loads.load(Ordering::SeqCst), 0);

        settings.memory_protection_mode = MemoryProtectionMode::Off;
        api.set_load_policy(&settings, "cpu");
        assert!(api.acquire_model_load(&backend, "model").await.unwrap().is_none());
        assert_eq!(send().await.unwrap().status(), StatusCode::OK);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        native.abort();
    }

    #[tokio::test]
    async fn queued_placement_uses_the_current_combined_ram_policy() {
        use axum::{routing::{get,post},Json,Router};
        let resident=Arc::new(AtomicBool::new(true));let reported=resident.clone();let released=resident.clone();
        let host=||json!({"devices":[{"kind":"host","name":"CPU","model":1024*1024,"context":0,"compute":0}]});
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move{axum::serve(listener,Router::new().route("/models",get(move||{let resident=reported.clone();async move{Json(json!({"data":[
            {"id":"first","status":{"value":if resident.load(Ordering::SeqCst){"loaded"}else{"unloaded"}},"memory":{"effective":host()}},
            {"id":"second","status":{"value":"unloaded"},"memory":{"min":host(),"max":host()}}
        ]}))}})).route("/metrics",get(||async{"llamacpp:requests_processing 0\nllamacpp:requests_deferred 0"})).route("/models/unload",post(move||{let resident=released.clone();async move{resident.store(false,Ordering::SeqCst);Json(json!({"success":true}))}}))).await.unwrap()});
        let mut settings=Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, runner_memory_limit_mib:1024,model_profiles:["first","second"].into_iter().map(|alias|crate::settings::ModelProfile{api_alias:alias.into(),..Default::default()}).collect(),..Default::default()};
        let policy=Arc::new(std::sync::RwLock::new(Policy::from_settings(&settings,"cpu")));let gate=Arc::new(tokio::sync::Mutex::new(()));let held=gate.clone().lock_owned().await;let admission=Arc::new(Mutex::new(Admission::default()));let working=admit(&admission, "first".into(), false).unwrap();let client=reqwest::Client::new();
        let pending=acquire(gate,policy.clone(),admission,&client,&backend,"second",false);tokio::pin!(pending);
        assert!(tokio::time::timeout(Duration::from_millis(20),&mut pending).await.is_err());
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
        settings.runner_memory_limit_mib=1;*policy.write().unwrap()=Policy::from_settings(&settings,"cpu");drop(held);
        assert!(tokio::time::timeout(Duration::from_millis(150),&mut pending).await.is_err(),"The old loose policy must not admit two children under the new limit");
        drop(working);drop(tokio::time::timeout(Duration::from_secs(3),pending).await.unwrap().unwrap());assert!(!resident.load(Ordering::SeqCst));native.abort();
    }

    #[tokio::test]
    async fn a_child_still_loading_is_never_retargeted_as_a_cold_model() {
        use axum::{routing::get,Json,Router};
        let ready=Arc::new(AtomicBool::new(false));let reported=ready.clone();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move {axum::serve(listener,Router::new().route("/models",get(move || {let ready=reported.clone();async move {Json(json!({"data":[{"id":"model","status":{"value":if ready.load(Ordering::SeqCst){"loaded"}else{"loading"}}}]}))}}))).await.unwrap()});
        let settings=Settings {model_profiles:vec![crate::settings::ModelProfile {api_alias:"model".into(),..Default::default()}],..Default::default()};
        let mut policy=Policy::from_settings(&settings,"metal");
        policy.fit=Some(ColdFit {path:std::env::temp_dir().join(format!("missing-{}.ini",uuid::Uuid::new_v4())),report:None,auto_device:None});
        let policy=Arc::new(std::sync::RwLock::new(policy));let gate=Arc::new(tokio::sync::Mutex::new(()));let admission=Arc::new(Mutex::new(Admission::default()));let client=reqwest::Client::new();
        assert!(tokio::time::timeout(Duration::from_millis(150),acquire(gate.clone(),policy.clone(),admission.clone(),&client,&backend,"model",false)).await.is_err());
        ready.store(true,Ordering::SeqCst);
        assert!(acquire(gate,policy,admission,&client,&backend,"model",false).await.unwrap().is_none());
        native.abort();
    }

    #[test]
    fn dedicated_gpu_host_spill_cannot_bypass_minimum_ram_admission() {
        let settings=Settings {model_profiles:vec![crate::settings::ModelProfile {api_alias:"gpu".into(),..Default::default()}],..Default::default()};
        let policy=Policy::from_settings(&settings,"vulkan");
        assert!(policy.shared.contains("gpu"));
        let host=|bytes|json!({"devices":[{"kind":"host","name":"CPU","model":bytes,"context":0,"compute":0}]});
        let row=|memory|vec![json!({"id":"gpu","memory":{"min":memory}})];
        assert!(minimum_host_fits(&policy, &row(host(u64::MAX)), "gpu").is_err());
        assert_eq!(minimum_host_fits(&policy, &row(host(0)), "gpu"), Ok(true));
        assert_eq!(minimum_host_fits(&policy, &row(Value::Null), "gpu"), Ok(true), "Unknown footprint is not a fabricated refusal or proof of co-residency");
    }

    #[test]
    fn one_slot_still_refreshes_automatic_placement_and_host_admission() {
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
        assert!(policy.shared.contains("model"));
        assert!(policy.shared_memory_scheduling());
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
        assert!(admit(&fixture.admission, "first".into(), false).is_err());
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
        let working = admit(&fixture.admission, "first".into(), false).unwrap();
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
        let first = admit(&fixture.admission, "first".into(), false).unwrap();
        let second = admit(&fixture.admission, "second".into(), false).unwrap();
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
        let request = admit(&fixture.admission, "first".into(), false).unwrap();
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
        let request = admit(&fixture.admission, "second".into(), false).unwrap();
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
            memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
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
