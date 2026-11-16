//! Transactional updates of the router's lazy-loaded profile catalog.
//! Incoming model work is gated, while unrelated existing streams keep running.
use super::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn empty_catalog() -> Value {
    json!({"object":"list","data":[]})
}
fn preset(settings: &Settings) -> Result<String, String> {
    let runtime = library::runtime_settings(settings)?;
    let settings = &runtime;
    if settings
        .model_profiles
        .iter()
        .any(|profile| profile.enabled)
    {
        library::generate_preset(settings)
    } else {
        settings.validate()?;
        Ok("[*]\nload-on-startup = false\n".into())
    }
}

/// Compare effective engine options, not profile ids, labels, or section order.
/// Inherited global defaults are merged before comparison: an explicit override
/// is unaffected when a different application default changes.
fn resolved_sections(ini: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut global = BTreeMap::new();
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = "*".to_owned();
    for line in ini
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with(';'))
    {
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].to_owned();
            if current != "*" {
                sections.entry(current.clone()).or_default();
            }
        } else if let Some((key, value)) = line.split_once('=') {
            let target = if current == "*" {
                &mut global
            } else {
                sections.entry(current.clone()).or_default()
            };
            target.insert(key.trim().into(), value.trim().into());
        }
    }
    sections
        .into_iter()
        .map(|(alias, local)| {
            let mut effective = global.clone();
            effective.extend(local);
            (alias, effective)
        })
        .collect()
}
fn affected_aliases(previous: &str, next: &str) -> BTreeSet<String> {
    let before = resolved_sections(previous);
    let after = resolved_sections(next);
    before
        .keys()
        .chain(after.keys())
        .filter(|alias| before.get(*alias) != after.get(*alias))
        .cloned()
        .collect()
}
struct CatalogPlan {
    path: PathBuf,
    saved_preset: Option<Vec<u8>>,
    next_ini: String,
    affected: BTreeSet<String>,
}
pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let temporary = path.with_file_name(format!(".models-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        file.write_all(contents)
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        fs::rename(&temporary, path).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// These synchronous operations run outside Core's runner lock. A small helper
/// thread also makes callers inside a Tokio runtime safe (no nested block_on).
fn private_request(
    backend: &str,
    path: &str,
    body: Option<Value>,
    timeout: Duration,
) -> Result<String, String> {
    let url = format!("{backend}{path}");
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        runtime.block_on(async move {
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()
                .map_err(|error| error.to_string())?;
            let request = match body {
                Some(body) => client.post(&url).json(&body),
                None => client.get(&url),
            };
            let mut response = request
                .send()
                .await
                .map_err(|error| format!("Provider catalog request failed: {error}"))?;
            let status = response.status();
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
                if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
                    return Err("Provider catalog response exceeds the size limit".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
            if !status.is_success() {
                return Err(format!(
                    "Provider catalog returned {status}: {}",
                    text.chars().take(500).collect::<String>()
                ));
            }
            Ok(text)
        })
    })
    .join()
    .map_err(|_| "Provider catalog worker failed".to_owned())?
}
fn router_models(backend: &str) -> Result<Value, String> {
    serde_json::from_str(&private_request(
        backend,
        "/models",
        None,
        Duration::from_secs(2),
    )?)
    .map_err(|error| format!("Invalid provider catalog: {error}"))
}
fn model_rows(value: &Value) -> Result<&Vec<Value>, String> {
    value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Provider returned an invalid model catalog".into())
}
fn verify_catalog(
    value: &Value,
    expected: &Settings,
    must_be_unloaded: &BTreeSet<String>,
) -> Result<(), String> {
    let rows = model_rows(value)?;
    let expected: BTreeSet<_> = library::runtime_profiles(expected)?.into_iter().map(|profile| profile.api_alias).collect();
    let actual: BTreeSet<_> = rows.iter().filter_map(|row| row["id"].as_str().map(str::to_owned)).collect();
    if expected != actual {
        return Err("Provider did not apply the complete updated model catalog".into());
    }
    for row in rows {
        if row["id"]
            .as_str()
            .is_some_and(|alias| must_be_unloaded.contains(alias))
            && row.pointer("/status/value").and_then(Value::as_str) != Some("unloaded")
        {
            return Err(
                "An updated model was unexpectedly activated while applying its profile".into(),
            );
        }
    }
    Ok(())
}
fn query_path(path: &str, alias: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("model", alias)
        .append_pair("autoload", "false")
        .finish();
    format!("{path}?{query}")
}
fn model_is_busy(backend: &str, alias: &str) -> Result<bool, String> {
    let metrics = private_request(
        backend,
        &query_path("/metrics", alias),
        None,
        Duration::from_secs(2),
    )?;
    let mut processing = None;
    let mut deferred = None;
    for line in metrics.lines().filter(|line| !line.starts_with('#')) {
        let mut words = line.split_whitespace();
        let (Some(name), Some(value)) = (
            words.next(),
            words.next().and_then(|value| value.parse::<f64>().ok()),
        ) else {
            continue;
        };
        match name.split('{').next().unwrap_or(name) {
            "llamacpp:requests_processing" => processing = Some(value),
            "llamacpp:requests_deferred" => deferred = Some(value),
            _ => {}
        }
    }
    let (Some(processing), Some(deferred)) = (processing, deferred) else {
        return Err("Cannot verify whether the affected model is idle. Retry after it unloads, or stop the provider.".into());
    };
    if processing > 0.0 || deferred > 0.0 {
        return Ok(true);
    }
    let slots: Value = serde_json::from_str(&private_request(
        backend,
        &query_path("/slots", alias),
        None,
        Duration::from_secs(2),
    )?)
    .map_err(|error| error.to_string())?;
    let slots = slots
        .as_array()
        .ok_or_else(|| "Cannot verify the affected model's inference slots".to_owned())?;
    Ok(slots
        .iter()
        .any(|slot| slot["is_processing"].as_bool().unwrap_or(true)))
}

impl Runner {
    pub(crate) fn refresh_model_metadata(&self, settings: &Settings) -> Result<(), String> {
        self.api_server.as_ref().map_or(Ok(()), |api| api.refresh_metadata(settings).map(|_| ()))
    }
    pub fn mutation_state(&self) -> Value {
        self.api_server.as_ref().map(|server|server.activity_snapshot()).unwrap_or_else(||json!({"busyAliases":[],"transitioningAliases":[],"activeRequests":0,"catalogUpdating":false,"unknownActivity":false}))
    }
    fn ensure_engine_running(&self) -> Result<(), String> {
        let lifecycle = self
            .process_guard
            .as_ref()
            .map(|guard| guard.lifecycle.clone());
        let _locked = lifecycle
            .as_ref()
            .map(|lifecycle| {
                lifecycle
                    .lock()
                    .map_err(|_| "Provider lifecycle unavailable")
            })
            .transpose()?;
        #[cfg(unix)]
        if let Some(guard) = self.process_guard.as_ref() {
            if guard.cleanup_before_reap()? {
                return Err("Provider exited during catalog setup".into());
            }
        }
        let child = self
            .child
            .as_ref()
            .ok_or("Provider stopped during catalog setup")?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let result = unsafe {
                windows_sys::Win32::System::Threading::WaitForSingleObject(
                    child.as_raw_handle() as _,
                    0,
                )
            };
            if result != windows_sys::Win32::Foundation::WAIT_TIMEOUT {
                return Err("Provider exited during catalog setup".into());
            }
        }
        #[cfg(unix)]
        let _ = child;
        Ok(())
    }
    pub(super) fn wait_catalog_ready(&mut self, settings: &Settings) -> Result<(), String> {
        let backend = self
            .backend_endpoint
            .clone()
            .ok_or("Provider backend is unavailable")?;
        let expected = library::runtime_profiles(settings)?.into_iter().map(|profile| profile.api_alias).collect();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut last_error = "Provider startup timed out".to_owned();
        loop {
            self.ensure_engine_running()?;
            if private_request(&backend, "/health", None, Duration::from_millis(500)).is_ok() {
                match router_models(&backend)
                    .and_then(|value| verify_catalog(&value, settings, &expected))
                {
                    Ok(()) => {
                        self.ensure_engine_running()?;
                        return Ok(());
                    }
                    Err(error) => last_error = error,
                }
            }
            if Instant::now() >= deadline {
                return Err(last_error);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(test)]
    pub fn reconfigure_catalog(
        &mut self,
        previous: &Settings,
        next: &Settings,
        data_dir: &Path,
        resources: &Path,
    ) -> Result<(), String> {
        self.reconfigure_settings(previous, next, data_dir, resources, true)
    }
    /// Native options and file operations share admission. Label/visibility
    /// edits publish both route views atomically without blocking inference.
    pub fn reconfigure_settings(
        &mut self,
        previous: &Settings,
        next: &Settings,
        data_dir: &Path,
        resources: &Path,
        catalog_changed: bool,
    ) -> Result<(), String> {
        self.reconfigure_settings_transaction(
            previous, next, data_dir, resources, catalog_changed, true, || Ok(()),
        )
    }
    pub(crate) fn reconfigure_settings_then(
        &mut self,
        previous: &Settings,
        next: &Settings,
        data_dir: &Path,
        resources: &Path,
        catalog_changed: bool,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.reconfigure_settings_transaction(previous, next, data_dir, resources, catalog_changed, false, commit)
    }
    fn reconfigure_settings_transaction(
        &mut self, previous: &Settings, next: &Settings, data_dir: &Path,
        resources: &Path, catalog_changed: bool, allow_metadata_publication: bool,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let api = self
            .api_server
            .clone()
            .ok_or("Provider API is unavailable")?;
        let preset_lock = api.load_preset_lock()?;
        let _preset_transaction = preset_lock.lock().map_err(|_| "Model allocation settings are unavailable")?;
        let plan = catalog_changed
            .then(|| self.catalog_plan(previous, next, data_dir))
            .transpose()?;
        let affected = plan
            .as_ref()
            .map(|plan| plan.affected.clone())
            .unwrap_or_default();
        if allow_metadata_publication && affected.is_empty()
            && crate::provider_mutation::model_metadata_only_changed(previous, next) {
            // This path is reachable only from a normal settings write, never
            // from staged deletion. Build without closing admission; publish
            // both route views in one swap and retain the existing load policy.
            let publication = api.prepare_metadata_update(next)?;
            if self.child.is_some() { self.ensure_engine_running()?; }
            return api.publish_metadata_update(publication);
        }
        let baseline_preset = if let Some(plan) = plan.as_ref() {
            plan.saved_preset.clone()
        } else {
            fs::read(data_dir.join("models.ini")).ok()
        };
        let update = api.begin_update(&affected)?;
        let mut catalog_applied = false;
        if let Some(plan) = plan {
            self.reconfigure_catalog_under_update(previous, next, resources, &update, plan)?;
            catalog_applied = true;
        }
        if let Err(error) = commit() {
            let rollback = (|| {
                if catalog_applied {
                    let plan = self.catalog_plan(next, previous, data_dir)?;
                    self.reconfigure_catalog_under_update(
                        next, previous, resources, &update, plan,
                    )?;
                }
                Ok::<(), String>(())
            })();
            if let Err(rollback) = rollback {
                let restored =
                    restore_preset(&data_dir.join("models.ini"), baseline_preset.as_deref());
                let error = format!(
                    "{error}. Could not restore the previous provider configuration: {rollback}{}",
                    restored
                        .err()
                        .map(|restore| format!(". Could not restore its preset: {restore}"))
                        .unwrap_or_default()
                );
                return self.fail_reconfiguration(&api, previous, error);
            }
            return Err(error);
        }
        api.set_load_policy(next,self.device_report.as_ref().map(|report|report.recommended.backend.as_str()).unwrap_or("cpu"));
        api.set_cold_fit(data_dir.join("models.ini"), self.device_report.clone(), self.auto_device.clone())?;
        Ok(())
    }
    fn fail_reconfiguration(
        &mut self,
        api: &crate::model_api::ApiServer,
        previous: &Settings,
        error: String,
    ) -> Result<(), String> {
        let old_started = self.started;
        self.stop()?;
        self.api_server = Some(api.clone());
        self.started = old_started.or_else(|| Some(Instant::now()));
        self.endpoint = Some(format!("http://127.0.0.1:{}", previous.api_port));
        self.runtime_path = None;
        api.configure(String::new(), empty_catalog())?;
        self.last_error = Some(format!(
            "{error}. The model engine was stopped; restart the provider to try again."
        ));
        self.push("error", self.last_error.clone().unwrap());
        Err(self.last_error.clone().unwrap())
    }
    fn catalog_plan(
        &self,
        previous: &Settings,
        next: &Settings,
        data_dir: &Path,
    ) -> Result<CatalogPlan, String> {
        if let Some(binary)=self.runtime_path.as_ref() {
            runtime_selection::ensure_vulkan_policy(binary,next,self.device_report.as_ref())?;
        }
        let path = data_dir.join("models.ini");
        let saved_preset = fs::read(&path).ok();
        let old_ini = if self.child.is_some() {
            String::from_utf8(
                saved_preset
                    .clone()
                    .ok_or("The active provider preset is missing")?,
            )
            .map_err(|error| error.to_string())?
        } else {
            preset(previous)?
        };
        let next_ini = super::fit_plan::preserve_live_targets(&old_ini, self.auto_preset(next, preset(next)?)?, next.memory_protection_enabled());
        let affected = affected_aliases(&old_ini, &next_ini);
        Ok(CatalogPlan {
            path,
            saved_preset,
            next_ini,
            affected,
        })
    }
    fn reconfigure_catalog_under_update(
        &mut self,
        previous: &Settings,
        next: &Settings,
        resources: &Path,
        update: &crate::model_api::CatalogUpdateGuard,
        plan: CatalogPlan,
    ) -> Result<(), String> {
        let api = self
            .api_server
            .clone()
            .ok_or("Provider API is unavailable")?;
        api.verify_update_guard(update, &plan.affected)?;
        let CatalogPlan {
            path,
            saved_preset,
            next_ini,
            affected,
        } = plan;
        let data_dir = path
            .parent()
            .ok_or("Provider data directory is unavailable")?;
        if self.catalog_only() && self.last_error.is_some() {
            // The user may correct configuration after recovery failed, but
            // settings changes must not implicitly restart the stopped engine.
            atomic_write(&path, next_ini.as_bytes())?;
            return api.configure(String::new(), empty_catalog());
        }
        // Display names and database ids never alter the engine's preset.
        if affected.is_empty() {
            return api.configure_settings(self.backend_endpoint.clone().unwrap_or_default(), next);
        }
        if self.catalog_only() {
            if library::runtime_profiles(next)?.is_empty() {
                return api.configure_settings(String::new(), next);
            }
            let mut replacement = Runner::default();
            replacement.logs = self.logs.clone();
            let result = replacement
                .start_with_api(next, data_dir, resources, Some(api.clone()), false)
                .and_then(|()| replacement.wait_catalog_ready(next));
            if let Err(error) = result {
                let cleanup = replacement.stop();
                restore_preset(&path, saved_preset.as_deref())?;
                // The old empty listener remains owned by self throughout.
                api.configure(String::new(), empty_catalog())?;
                return Err(match cleanup {
                    Ok(()) => error,
                    Err(cleanup) => {
                        format!("{error}. Could not finish stopping the failed runtime: {cleanup}")
                    }
                });
            }
            api.configure_settings(
                replacement
                    .backend_endpoint
                    .clone()
                    .ok_or("Provider backend is unavailable")?,
                next,
            )?;
            std::mem::swap(self, &mut replacement);
            return Ok(());
        }

        let backend = self
            .backend_endpoint
            .clone()
            .or_else(|| api.backend().ok())
            .ok_or("Provider backend is unavailable")?;
        let models = router_models(&backend)?;
        let logs: Vec<_> = self
            .logs
            .lock()
            .map_err(|_| "Provider lifecycle status unavailable")?
            .iter()
            .cloned()
            .collect();
        for row in model_rows(&models)? {
            let Some(alias) = row["id"].as_str().filter(|alias| affected.contains(*alias)) else {
                continue;
            };
            let state = super::catalog_model_state(
                row.pointer("/status/value")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown"),
                alias,
                &logs,
            );
            match state.as_str() {
                "unloaded" => {}
                "loaded" => {
                    if model_is_busy(&backend, alias)? {
                        return Err(format!("Wait for {alias}'s current generation to finish before changing its profile"));
                    }
                }
                // Sleeping children have no inference slots processing. Do
                // not query /slots: that task would wake the model itself.
                "sleeping" => {}
                _ => {
                    return Err(format!(
                    "Wait for {alias} to finish loading or unloading before changing its profile"
                ))
                }
            }
        }

        atomic_write(&path, next_ini.as_bytes())?;
        let apply = private_request(&backend, "/models?reload=1", None, Duration::from_secs(20))
            .and_then(|text| {
                serde_json::from_str::<Value>(&text).map_err(|error| error.to_string())
            })
            .and_then(|value| verify_catalog(&value, next, &affected))
            .and_then(|()| {
                self.ensure_engine_running()?;
                api.configure_settings(backend.clone(), next)
            });
        if let Err(error) = apply {
            let restored = restore_preset(&path, saved_preset.as_deref());
            let rollback = restored
                .and_then(|()| {
                    private_request(&backend, "/models?reload=1", None, Duration::from_secs(20))
                        .map(|_| ())
                })
                .and_then(|()| router_models(&backend))
                .and_then(|value| verify_catalog(&value, previous, &BTreeSet::new()));
            if rollback.is_ok() {
                api.configure_settings(backend, previous)?;
                return Err(error);
            }
            // A failed rollback must not advertise a dead or partially
            // reconciled backend.
            self.fail_reconfiguration(
                &api,
                previous,
                format!(
                    "{error}. Could not restore the active catalog: {}",
                    rollback.unwrap_err()
                ),
            )
        } else {
            if library::runtime_profiles(next)?.is_empty() {
                let started = self.started;
                self.stop()?;
                api.configure(String::new(), empty_catalog())?;
                self.api_server = Some(api);
                self.started = started.or_else(|| Some(Instant::now()));
                self.endpoint = Some(format!("http://127.0.0.1:{}", next.api_port));
                self.runtime_path = None;
            }
            Ok(())
        }
    }
}
pub(super) fn restore_preset(path: &Path, previous: Option<&[u8]>) -> Result<(), String> {
    match previous {
        Some(contents) => atomic_write(path, contents),
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scanning_changed_headers_refreshes_public_and_private_metadata_without_interrupting_streams() {
        use axum::{body::Body, routing::post, response::Response, Json, Router};
        use std::convert::Infallible;
        fn header(context: u32, temperature: f64, levels: &[&str]) -> Vec<u8> {
            fn text(value: &str) -> Vec<u8> { let mut out=(value.len() as u64).to_le_bytes().to_vec();out.extend(value.as_bytes());out }
            let domain = levels.iter().map(|value| format!("'{value}'")).collect::<Vec<_>>().join(",");
            let template = format!("{{% if reasoning_effort not in [{domain}] %}}{{{{ raise_exception('unsupported') }}}}{{% endif %}}");
            let fields = [("general.architecture",8u32,text("llama")),("llama.context_length",4,context.to_le_bytes().to_vec()),
                ("general.sampling.temp",12,temperature.to_le_bytes().to_vec()),("tokenizer.chat_template",8,text(&template))];
            let mut out=b"GGUF".to_vec();out.extend(3u32.to_le_bytes());out.extend(1u64.to_le_bytes());out.extend((fields.len() as u64).to_le_bytes());
            for (key,kind,value) in fields {out.extend(text(key));out.extend(kind.to_le_bytes());out.extend(value);}
            out.extend(text("blk.0.ffn_down.weight"));out.extend(1u32.to_le_bytes());out.extend(32u64.to_le_bytes());out.extend(2u32.to_le_bytes());out.extend(0u64.to_le_bytes());
            out.resize(out.len().div_ceil(32)*32+32,0);out
        }
        let root=std::env::temp_dir().join(format!("hstudio-scan-metadata-{}",uuid::Uuid::new_v4()));
        let folder=root.join("models");fs::create_dir_all(&folder).unwrap();let model=folder.join("model.gguf");
        fs::write(&model,header(8192,0.2,&["low","high"])).unwrap();
        let state=crate::CoreState::new(root.join("data"),root.join("runtime")).unwrap();
        let mut settings=state.settings_snapshot().unwrap();settings.model_directories=vec![folder.to_string_lossy().into()];settings.download_directory=folder.to_string_lossy().into();
        let primary=crate::settings::ModelProfile {id:"public-id".into(),api_alias:"public".into(),name:"Keep my name".into(),is_default:true,
            discovery_directory:Some(folder.to_string_lossy().into()),model_path:model.to_string_lossy().into(),context_size:Some(4096),..Default::default()};
        let mut private=primary.clone();private.id="private-id".into();private.api_alias="private".into();private.is_default=false;private.enabled=false;private.temperature=Some(0.42);
        settings.model_profiles=vec![primary,private];state.persist_settings(settings).unwrap();state.scan().unwrap();
        let saved=state.settings_snapshot().unwrap();
        let released=Arc::new(tokio::sync::Notify::new());let served_release=released.clone();
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let backend=format!("http://{}",listener.local_addr().unwrap());
        let native=tokio::spawn(async move {
            let app=Router::new().route("/models",axum::routing::get(||async{Json(json!({"data":[]}))})).route("/v1/chat/completions",post(move||{
                let release=served_release.clone();async move {
                    let stream=futures_util::stream::unfold((0,release),|(step,release)|async move{
                        match step {0=>Some((Ok::<_,Infallible>("data: {\"choices\":[{\"delta\":{\"content\":\"before\"}}]}\n\n"),(1,release))),
                            1=>{release.notified().await;Some((Ok("data: [DONE]\n\n"),(2,release)))},_=>None}
                    });Response::builder().header("content-type","text/event-stream").body(Body::from_stream(stream)).unwrap()
                }
            }));axum::serve(listener,app).await.unwrap();
        });
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let endpoint=format!("http://{}",listener.local_addr().unwrap());
        let api=crate::model_api::ApiServer::start(listener,backend.clone(),crate::model_api::catalog(&saved)).unwrap();api.configure_settings(backend.clone(),&saved).unwrap();
        {let mut runner=state.runner.lock().unwrap();runner.api_server=Some(api.clone());runner.endpoint=Some(endpoint.clone());runner.backend_endpoint=Some(backend);}
        let ini=state.data_dir.join("models.ini");fs::write(&ini,"unchanged engine preset").unwrap();
        let client=reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(8)).build().unwrap();
        let mut response=client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"public","messages":[],"stream":true})).send().await.unwrap();
        assert!(String::from_utf8_lossy(&response.chunk().await.unwrap().unwrap()).contains("before"));
        assert_eq!(api.activity_snapshot()["activeRequests"],1);
        fs::write(&model,header(32768,0.7,&["minimal","medium","max"])).unwrap();
        let models=state.scan().unwrap();assert_eq!(models[0].context_length,Some(32768));
        assert_eq!(state.settings_snapshot().unwrap(),saved,"metadata refresh must not rewrite user profiles");
        assert_eq!(fs::read_to_string(&ini).unwrap(),"unchanged engine preset");
        assert_eq!(api.activity_snapshot()["activeRequests"],1,"the existing response remains admitted");
        for (headers,count) in [(reqwest::header::HeaderMap::new(),1),(api.internal_headers(),2)] {
            let catalog:Value=client.get(format!("{endpoint}/v1/models")).headers(headers).send().await.unwrap().json().await.unwrap();
            let rows=catalog["data"].as_array().unwrap();assert_eq!(rows.len(),count,"public visibility is unchanged");
            for row in rows {
                assert_eq!(row["reasoning_effort_levels"],json!(["minimal","medium","max"]));
                assert_eq!(row["h_studio"]["model"]["modelContextTokens"],32768);
                assert_eq!(row["context_length"],4096);
                assert_eq!(row["h_studio"]["model"]["defaults"]["temperature"],if row["id"]=="private" {0.42}else{0.7});
            }
        }
        assert!(!api.refresh_metadata(&saved).unwrap(),"unchanged metadata must not publish a replacement route");
        state.scan().unwrap();assert_eq!(api.activity_snapshot()["activeRequests"],1);
        let native_update=api.begin_update(&BTreeSet::new()).unwrap();
        fs::write(&model,header(65536,0.9,&["low","xhigh"])).unwrap();
        assert_eq!(state.scan().unwrap()[0].context_length,Some(65536),"a delayed API publication must not discard fresh library metadata");
        assert!(state.metadata_catalog_refresh_pending.load(std::sync::atomic::Ordering::Acquire));
        drop(native_update);
        state.scan().unwrap();
        assert!(!state.metadata_catalog_refresh_pending.load(std::sync::atomic::Ordering::Acquire));
        let retried:Value=client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert_eq!(retried["data"][0]["h_studio"]["model"]["modelContextTokens"],65536,"retry must publish even though the next scan's library metadata is unchanged");
        assert_eq!(retried["data"][0]["reasoning_effort_levels"],json!(["low","xhigh"]));
        assert_eq!(state.settings_snapshot().unwrap(),saved);
        assert_eq!(fs::read_to_string(&ini).unwrap(),"unchanged engine preset");
        released.notify_one();assert!(String::from_utf8_lossy(&response.bytes().await.unwrap()).contains("[DONE]"));
        state.stop_runner().unwrap();drop(api);native.abort();fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn effective_diff_ignores_order_and_preserves_explicit_overrides() {
        let before =
            "[*]\nctx-size = 4096\n[a]\nmodel = a.gguf\nctx-size = 512\n[b]\nmodel = b.gguf\n";
        let after =
            "[*]\nctx-size = 8192\n[b]\nmodel = b.gguf\n[a]\nctx-size = 512\nmodel = a.gguf\n";
        assert_eq!(
            affected_aliases(before, after),
            BTreeSet::from(["b".into()])
        );
        assert_eq!(affected_aliases(before, before), BTreeSet::new());
    }
    #[test]
    fn remove_and_alias_rename_invalidate_old_and_new_names() {
        assert_eq!(
            affected_aliases("[a]\nmodel = a.gguf\n", "[b]\nmodel = a.gguf\n"),
            BTreeSet::from(["a".into(), "b".into()])
        );
        assert_eq!(
            affected_aliases("[a]\nmodel = a.gguf\n", "[*]\n"),
            BTreeSet::from(["a".into()])
        );
    }
    #[test]
    fn atomic_preset_can_be_restored_or_removed() {
        let directory =
            std::env::temp_dir().join(format!("hstudio-preset-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("models.ini");
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"next").unwrap();
        restore_preset(&path, Some(b"first")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        restore_preset(&path, None).unwrap();
        assert!(!path.exists());
        fs::remove_dir_all(directory).unwrap();
    }
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn commit_failure_keeps_admission_closed_until_full_rollback() {
        use axum::{extract::Request, routing::any, Json, Router};
        use std::{
            os::unix::process::CommandExt,
            sync::atomic::{AtomicUsize, Ordering},
        };
        for explicit_model in [true, false] {
            let directory = std::env::temp_dir().join(format!(
                "hstudio-settings-rollback-{}",
                uuid::Uuid::new_v4()
            ));
            fs::create_dir_all(&directory).unwrap();
            let model = directory.join("model.gguf");
            let header = crate::library::test_gguf_descriptor();
            fs::write(&model, header).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let endpoint = format!("http://127.0.0.1:{port}");
            let previous = Settings {
                api_port: port,
                model_profiles: vec![crate::settings::ModelProfile {
                    id: "one".into(),
                    api_alias: "one".into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                }],
                ..Settings::default()
            };
            let original = preset(&previous).unwrap();
            let path = directory.join("models.ini");
            fs::write(&path, &original).unwrap();
            let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", backend_listener.local_addr().unwrap());
            let runtime_catalog = Arc::new(Mutex::new(
                json!({"data":[{"id":"one","status":{"value":"unloaded"}}]}),
            ));
            let reloads = Arc::new(AtomicUsize::new(0));
            let inferences = Arc::new(AtomicUsize::new(0));
            let observed_statuses = Arc::new(Mutex::new(Vec::new()));
            let (served_catalog, served_reloads, served_inferences, served_statuses) = (
                runtime_catalog.clone(),
                reloads.clone(),
                inferences.clone(),
                observed_statuses.clone(),
            );
            let (served_path, served_endpoint) = (path.clone(), endpoint.clone());
            let backend_task = tokio::spawn(async move {
                let app = Router::new().fallback(any(move |request: Request| {
                    let (served_catalog, served_reloads, served_inferences, served_statuses) = (
                        served_catalog.clone(),
                        served_reloads.clone(),
                        served_inferences.clone(),
                        served_statuses.clone(),
                    );
                    let (served_path, served_endpoint) =
                        (served_path.clone(), served_endpoint.clone());
                    async move {
                        match request.uri().path() {
                            "/models" => {
                                if request.uri().query() == Some("reload=1") {
                                    served_reloads.fetch_add(1, Ordering::SeqCst);
                                    let rows: Vec<_> = resolved_sections(
                                        &fs::read_to_string(&served_path).unwrap(),
                                    )
                                    .keys()
                                    .map(|alias| json!({"id":alias,"status":{"value":"unloaded"}}))
                                    .collect();
                                    *served_catalog.lock().unwrap() = json!({"data":rows});
                                    // Attempt work both during forward apply and
                                    // during rollback after the commit fails.
                                    let response = reqwest::Client::builder()
                                        .no_proxy()
                                        .build()
                                        .unwrap()
                                        .post(format!("{served_endpoint}/v1/chat/completions"))
                                        .json(&json!({"model":"two","messages":[]}))
                                        .send()
                                        .await
                                        .unwrap();
                                    let status = response.status().as_u16();
                                    response.bytes().await.unwrap();
                                    served_statuses.lock().unwrap().push(status);
                                }
                                axum::response::IntoResponse::into_response(Json(
                                    served_catalog.lock().unwrap().clone(),
                                ))
                            }
                            "/v1/chat/completions" => {
                                served_inferences.fetch_add(1, Ordering::SeqCst);
                                axum::response::IntoResponse::into_response(Json(
                                    json!({"choices":[]}),
                                ))
                            }
                            _ => axum::response::IntoResponse::into_response(
                                axum::http::StatusCode::NOT_FOUND,
                            ),
                        }
                    }
                }));
                axum::serve(backend_listener, app).await.unwrap();
            });
            let api = crate::model_api::ApiServer::start(
                listener,
                backend.clone(),
                crate::model_api::catalog(&previous),
            )
            .unwrap();
            let mut command = Command::new("sleep");
            command.arg("60").process_group(0);
            let child = command.spawn().unwrap();
            let pid = child.id();
            let mut runner = Runner::default();
            runner.child = Some(child);
            runner.started = Some(Instant::now());
            runner.endpoint = Some(endpoint.clone());
            runner.api_server = Some(api);
            runner.backend_endpoint = Some(backend);
            let mut next = previous.clone();
            let mut second = next.model_profiles[0].clone();
            second.id = "two".into();
            second.api_alias = "two".into();
            next.model_profiles.push(second);
            next.memory_protection_mode = crate::settings::MemoryProtectionMode::Custom;
            next.memory_reserve_mib = 2048;
            let blocked_callback = || {
                let body = if explicit_model {
                    json!({"model":"two","messages":[]})
                } else {
                    json!({"messages":[]})
                };
                let error = private_request(
                    &endpoint,
                    "/v1/chat/completions",
                    Some(body),
                    Duration::from_secs(2),
                )
                .unwrap_err();
                assert!(
                    error.contains("503"),
                    "New work entered between catalog publication and rollback: {error}"
                );
                Err::<(), String>("Injected staged deletion failure".into())
            };
            let error = runner
                .reconfigure_settings_then(
                    &previous,
                    &next,
                    &directory,
                    &directory,
                    true,
                    blocked_callback,
                )
                .unwrap_err();
            assert!(error.starts_with("Injected"));
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            assert_eq!(reloads.load(Ordering::SeqCst), 2);
            assert_eq!(*observed_statuses.lock().unwrap(), vec![503, 503]);
            assert_eq!(inferences.load(Ordering::SeqCst), 0);
            assert_eq!(runner.child.as_ref().unwrap().id(), pid);
            assert_eq!(
                runtime_catalog.lock().unwrap()["data"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(runtime_catalog.lock().unwrap()["data"][0]["id"], "one");
            let catalog: Value = reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .get(format!("{endpoint}/v1/models"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(catalog["data"].as_array().unwrap().len(), 1);
            assert_eq!(catalog["data"][0]["id"], "one");
            assert_eq!(runner.mutation_state()["catalogUpdating"], false);
            assert_eq!(runner.mutation_state()["activeRequests"], 0);
            runner.stop().unwrap();
            backend_task.abort();
            fs::remove_dir_all(directory).unwrap();
        }
    }
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn lifecycle_and_private_work_guards_reject_only_affected_profiles_before_writing() {
        use axum::{extract::Request, routing::any, Json, Router};
        use std::{
            os::unix::process::CommandExt,
            sync::atomic::{AtomicUsize, Ordering},
        };
        // The router omits its unloading phase, so that case intentionally
        // reports loaded and supplies the matching lifecycle event instead.
        for (label, raw_state, unloading, metric_busy, slot_busy, reject) in [
            ("loading", "loading", false, false, false, true),
            ("unloading", "loaded", true, false, false, true),
            ("sleeping", "sleeping", false, false, false, false),
            ("processing", "loaded", false, true, false, true),
            ("slot processing", "loaded", false, false, true, true),
        ] {
            let directory = std::env::temp_dir()
                .join(format!("hstudio-catalog-state-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&directory).unwrap();
            let model = directory.join("model.gguf");
            let header = crate::library::test_gguf_descriptor();
            fs::write(&model, header).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let previous = Settings {
                api_port: port,
                model_profiles: vec![crate::settings::ModelProfile {
                    id: "one".into(),
                    api_alias: "one".into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                }],
                ..Settings::default()
            };
            let path = directory.join("models.ini");
            let original = preset(&previous).unwrap();
            fs::write(&path, &original).unwrap();
            let original_sections = resolved_sections(&original);
            let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", backend_listener.local_addr().unwrap());
            let reloads = Arc::new(AtomicUsize::new(0));
            let metrics = Arc::new(AtomicUsize::new(0));
            let slots = Arc::new(AtomicUsize::new(0));
            let (seen_reload, seen_metrics, seen_slots) =
                (reloads.clone(), metrics.clone(), slots.clone());
            let served_path = path.clone();
            let backend_task = tokio::spawn(async move {
                let app=Router::new().fallback(any(move |request:Request| {
                    let (seen_reload,seen_metrics,seen_slots)=(seen_reload.clone(),seen_metrics.clone(),seen_slots.clone());
                    let (served_path,original_sections)=(served_path.clone(),original_sections.clone());
                    async move {
                        match request.uri().path() {
                            "/models"=>{
                                if request.uri().query()==Some("reload=1") {seen_reload.fetch_add(1,Ordering::SeqCst);}
                                let current=resolved_sections(&fs::read_to_string(&served_path).unwrap());
                                let rows:Vec<_>=current.iter().map(|(alias,options)|json!({"id":alias,"status":{"value":if original_sections.get(alias)==Some(options) {raw_state}else{"unloaded"}}})).collect();
                                axum::response::IntoResponse::into_response(Json(json!({"data":rows})))
                            },
                            "/metrics"=>{
                                seen_metrics.fetch_add(1,Ordering::SeqCst);
                                axum::response::IntoResponse::into_response(format!("llamacpp:requests_processing {}\nllamacpp:requests_deferred 0\n",usize::from(metric_busy)))
                            },
                            "/slots"=>{
                                seen_slots.fetch_add(1,Ordering::SeqCst);
                                axum::response::IntoResponse::into_response(Json(json!([{"is_processing":slot_busy}])))
                            },
                            _=>axum::response::IntoResponse::into_response(axum::http::StatusCode::NOT_FOUND),
                        }
                    }
                }));
                axum::serve(backend_listener, app).await.unwrap();
            });
            let api = crate::model_api::ApiServer::start(
                listener,
                backend.clone(),
                crate::model_api::catalog(&previous),
            )
            .unwrap();
            let mut command = Command::new("sleep");
            command.arg("60").process_group(0);
            let child = command.spawn().unwrap();
            let pid = child.id();
            let mut runner = Runner::default();
            runner.child = Some(child);
            runner.started = Some(Instant::now());
            runner.endpoint = Some(format!("http://127.0.0.1:{port}"));
            runner.api_server = Some(api);
            runner.backend_endpoint = Some(backend.clone());
            if unloading {
                runner.push("info", "stopping model instance name=one".into());
            }
            let mut changed = previous.clone();
            changed.model_profiles[0].temperature = Some(0.25);
            let result = runner.reconfigure_catalog(&previous, &changed, &directory, &directory);
            if reject {
                assert!(
                    result.is_err(),
                    "{label} allowed an affected profile mutation"
                );
                assert_eq!(
                    fs::read_to_string(&path).unwrap(),
                    original,
                    "{label} wrote the preset before rejecting"
                );
                assert_eq!(
                    reloads.load(Ordering::SeqCst),
                    0,
                    "{label} requested a router reload before rejecting"
                );
            } else {
                result.unwrap();
                assert_eq!(reloads.load(Ordering::SeqCst), 1);
                assert_eq!(
                    metrics.load(Ordering::SeqCst),
                    0,
                    "Sleeping edit must not query or wake the child"
                );
                assert_eq!(
                    slots.load(Ordering::SeqCst),
                    0,
                    "Sleeping edit must not enqueue a slots task"
                );
                assert_eq!(
                    router_models(&backend).unwrap()["data"][0]["status"]["value"],
                    "unloaded"
                );
            }
            if reject {
                let before_metrics = metrics.load(Ordering::SeqCst);
                let before_slots = slots.load(Ordering::SeqCst);
                let mut unrelated = previous.clone();
                let mut second = previous.model_profiles[0].clone();
                second.id = "two".into();
                second.api_alias = "two".into();
                unrelated.model_profiles.push(second);
                runner
                    .reconfigure_catalog(&previous, &unrelated, &directory, &directory)
                    .unwrap();
                assert_eq!(runner.child.as_ref().unwrap().id(), pid);
                assert_eq!(reloads.load(Ordering::SeqCst), 1);
                assert_eq!(metrics.load(Ordering::SeqCst), before_metrics);
                assert_eq!(slots.load(Ordering::SeqCst), before_slots);
                let catalog = router_models(&backend).unwrap();
                assert!(
                    model_rows(&catalog)
                        .unwrap()
                        .iter()
                        .any(|row| row["id"] == "one" && row["status"]["value"] == raw_state),
                    "Unrelated edit changed the {label} child"
                );
                assert!(model_rows(&catalog)
                    .unwrap()
                    .iter()
                    .any(|row| row["id"] == "two" && row["status"]["value"] == "unloaded"));
            }
            runner.stop().unwrap();
            backend_task.abort();
            fs::remove_dir_all(directory).unwrap();
        }
    }
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rejected_reload_restores_preset_and_catalog_or_keeps_an_empty_listener() {
        use axum::{body::Body, extract::RawQuery, http::Response, routing::get, Router};
        use std::{
            os::unix::process::CommandExt,
            sync::atomic::{AtomicUsize, Ordering},
        };
        for rollback_fails in [false, true] {
            let directory = std::env::temp_dir()
                .join(format!("hstudio-preset-rollback-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&directory).unwrap();
            let model = directory.join("model.gguf");
            let header = crate::library::test_gguf_descriptor();
            fs::write(&model, header).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let previous = Settings {
                api_port: port,
                model_profiles: vec![crate::settings::ModelProfile {
                    id: "one".into(),
                    api_alias: "one".into(),
                    model_path: model.to_string_lossy().into(),
                    ..Default::default()
                }],
                ..Settings::default()
            };
            let original = preset(&previous).unwrap();
            fs::write(directory.join("models.ini"), &original).unwrap();
            let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = format!("http://{}", backend_listener.local_addr().unwrap());
            let reloads = Arc::new(AtomicUsize::new(0));
            let observed = reloads.clone();
            let backend_task = tokio::spawn(async move {
                let app = Router::new().route(
                    "/models",
                    get(move |RawQuery(query): RawQuery| {
                        let observed = observed.clone();
                        async move {
                            let reload = query.as_deref() == Some("reload=1");
                            let fails = reload
                                && (observed.fetch_add(1, Ordering::SeqCst) == 0 || rollback_fails);
                            Response::builder()
                                .status(if fails { 500 } else { 200 })
                                .header("content-type", "application/json")
                                .body(Body::from(
                                    if fails {
                                        json!({"error":"fixture rejects reload"})
                                    } else {
                                        json!({"data":[{"id":"one","status":{"value":"unloaded"}}]})
                                    }
                                    .to_string(),
                                ))
                                .unwrap()
                        }
                    }),
                );
                axum::serve(backend_listener, app).await.unwrap();
            });
            let api = crate::model_api::ApiServer::start(
                listener,
                backend.clone(),
                crate::model_api::catalog(&previous),
            )
            .unwrap();
            let mut command = Command::new("sleep");
            command.arg("60").process_group(0);
            let child = command.spawn().unwrap();
            let pid = child.id();
            let mut runner = Runner::default();
            runner.child = Some(child);
            runner.started = Some(Instant::now());
            runner.endpoint = Some(format!("http://127.0.0.1:{port}"));
            runner.api_server = Some(api);
            runner.backend_endpoint = Some(backend);
            let mut next = previous.clone();
            let mut second = next.model_profiles[0].clone();
            second.id = "two".into();
            second.api_alias = "two".into();
            next.model_profiles.push(second);
            assert!(runner
                .reconfigure_catalog(&previous, &next, &directory, &directory)
                .is_err());
            assert_eq!(
                fs::read_to_string(directory.join("models.ini")).unwrap(),
                original
            );
            assert_eq!(reloads.load(Ordering::SeqCst), 2);
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let catalog: Value = client
                .get(format!("http://127.0.0.1:{port}/v1/models"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if rollback_fails {
                assert!(runner.catalog_only());
                assert!(runner.running());
                assert!(runner
                    .last_error
                    .as_ref()
                    .unwrap()
                    .contains("restart the provider"));
                assert_eq!(catalog["data"], json!([]));
                assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
                assert!(client
                    .get(format!("http://127.0.0.1:{port}/health"))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .is_success());
            } else {
                assert_eq!(runner.child.as_ref().unwrap().id(), pid);
                assert_eq!(catalog["data"][0]["id"], "one");
                assert_eq!(catalog["data"].as_array().unwrap().len(), 1);
            }
            runner.stop().unwrap();
            backend_task.abort();
            fs::remove_dir_all(directory).unwrap();
        }
    }
    #[tokio::test]
    #[ignore = "Requires H_STUDIO_TEST_MODEL and the bundled native runtime"]
    async fn real_router_reconfigures_idle_and_unloaded_profiles_without_eager_activation() {
        let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").unwrap())
            .canonicalize()
            .unwrap();
        let directory =
            std::env::temp_dir().join(format!("hstudio-live-catalog-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut settings = Settings {
            api_port: port,
            context_size: 2048,
            gpu_layers: "0".into(),
            ..Settings::default()
        };
        let mut runner = Runner::default();
        runner.start(&settings, &directory, &resources).unwrap();
        let endpoint = runner.endpoint.clone().unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap();
        let old = settings.clone();
        settings.model_profiles.push(crate::settings::ModelProfile {
            id: "one".into(),
            api_alias: "one".into(),
            model_path: model.to_string_lossy().into(),
            ..Default::default()
        });
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        let pid = runner.child.as_ref().unwrap().id();
        let backend = runner.backend_endpoint.clone().unwrap();
        assert_eq!(
            router_models(&backend).unwrap()["data"][0]["status"]["value"],
            "unloaded"
        );
        let mut answer = client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"one","messages":[{"role":"user","content":"Write a long numbered list."}],"max_tokens":256,"ignore_eos":true,"temperature":0,"stream":true})).send().await.unwrap();
        assert!(
            answer.status().is_success(),
            "{}",
            answer.text().await.unwrap()
        );
        assert!(answer.chunk().await.unwrap().is_some());
        assert_eq!(runner.mutation_state()["activeRequests"], 1);
        let mut forbidden = settings.clone();
        forbidden.model_profiles[0].context_size = Some(1024);
        let unchanged = fs::read(directory.join("models.ini")).unwrap();
        assert!(runner
            .reconfigure_catalog(&settings, &forbidden, &directory, &resources)
            .unwrap_err()
            .contains("current requests"));
        assert_eq!(fs::read(directory.join("models.ini")).unwrap(), unchanged);
        let old = settings.clone();
        let mut other = settings.model_profiles[0].clone();
        other.id = "two".into();
        other.api_alias = "two".into();
        settings.model_profiles.push(other);
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        assert_eq!(runner.child.as_ref().unwrap().id(), pid);
        assert!(
            answer.text().await.unwrap().contains("[DONE]"),
            "Unrelated catalog updates must preserve the original SSE stream"
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while runner.mutation_state()["activeRequests"] != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let loaded = router_models(&backend).unwrap();
        assert!(model_rows(&loaded)
            .unwrap()
            .iter()
            .any(|row| row["id"] == "one" && row["status"]["value"] == "loaded"));
        let old = settings.clone();
        settings.model_profiles[0].name = "New display name".into();
        settings.model_profiles[0].id = "database-id".into();
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        let loaded = router_models(&backend).unwrap();
        assert!(model_rows(&loaded)
            .unwrap()
            .iter()
            .any(|row| row["id"] == "one" && row["status"]["value"] == "loaded"));
        let old = settings.clone();
        settings.model_profiles[0].context_size = Some(1024);
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        assert_eq!(runner.child.as_ref().unwrap().id(), pid);
        for row in model_rows(&router_models(&backend).unwrap()).unwrap() {
            assert_eq!(row["status"]["value"], "unloaded");
        }
        // Reload the old alias, then rename its actual preset section. This
        // covers the engine caveat that alias-only metadata edits on a live
        // child are ignored: replacing the section must retire the old child.
        let answer=client.post(format!("{endpoint}/v1/chat/completions")).json(&json!({"model":"one","messages":[{"role":"user","content":"Say hello."}],"max_tokens":4,"temperature":0})).send().await.unwrap();
        assert!(
            answer.status().is_success(),
            "{}",
            answer.text().await.unwrap()
        );
        answer.bytes().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while runner.mutation_state()["activeRequests"] != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(model_rows(&router_models(&backend).unwrap())
            .unwrap()
            .iter()
            .any(|row| row["id"] == "one" && row["status"]["value"] == "loaded"));
        let old = settings.clone();
        settings.model_profiles[0].api_alias = "renamed".into();
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        assert_eq!(runner.child.as_ref().unwrap().id(), pid);
        let renamed = router_models(&backend).unwrap();
        assert!(!model_rows(&renamed)
            .unwrap()
            .iter()
            .any(|row| row["id"] == "one"));
        assert!(model_rows(&renamed)
            .unwrap()
            .iter()
            .any(|row| row["id"] == "renamed" && row["status"]["value"] == "unloaded"));
        let old = settings.clone();
        settings.model_profiles.clear();
        runner
            .reconfigure_catalog(&old, &settings, &directory, &resources)
            .unwrap();
        assert!(runner.catalog_only());
        assert!(runner.running());
        let advertised: Value = client
            .get(format!("{endpoint}/v1/models"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(advertised["data"], json!([]));
        assert!(client
            .get(format!("{endpoint}/health"))
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
        runner.stop().unwrap();
        fs::remove_dir_all(directory).unwrap();
    }
}
