//! Metadata lookup for one explicitly selected model. Catalogue neighbours are
//! never imported; no completion, props or load endpoint is called.
use super::SavedModel;
use crate::model_api::ModelDetails;
use serde_json::Value;
use std::time::Duration;

pub(super) async fn discover(model: &SavedModel) -> Option<ModelDetails> {
    tokio::time::timeout(Duration::from_secs(6), async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .build()
            .ok()?;
        let headers = model.request_headers().ok()?;
        let mut urls = vec![format!("{}/models", model.base_url)];
        if let Some(base) = model.base_url.strip_suffix("/v1") {
            urls.push(format!("{base}/models"));
        }
        for url in urls {
            let Ok(mut response) = client.get(url).headers(headers.clone()).send().await else {
                continue;
            };
            if matches!(response.status().as_u16(), 401 | 403) {
                return None;
            }
            if !response.status().is_success()
                || response
                    .content_length()
                    .is_some_and(|n| n > 2 * 1024 * 1024)
            {
                continue;
            }
            let mut bytes = Vec::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if let Some(details) = selected(&value, &model.model_id) {
                return Some(details);
            }
            if value.get("data").or_else(|| value.get("models")).and_then(Value::as_array)
                .is_some_and(|rows| rows.iter().any(|row| row["id"].as_str() == Some(&model.model_id))) {
                return Some(ModelDetails { provider: Some(crate::model_api::ProviderIdentity {
                    id: "openai-compatible".into(), protocol_version: 0, features: vec![],
                }), ..Default::default() });
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}
fn positive(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|n| *n > 0)
}
fn context(value: Option<&Value>) -> Option<u32> {
    positive(value)
        .filter(|n| (1024..=16_777_216).contains(n))
        .map(|n| n as u32)
}
fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty() && v.len() <= 160 && !v.chars().any(char::is_control))
        .map(str::to_owned)
}
fn levels(value: Option<&Value>) -> Option<Vec<String>> {
    let values = value?.as_array()?;
    if values.len() > 16 {
        return None;
    }
    let mut result = Vec::new();
    for value in values {
        let value = value.as_str()?;
        if value.is_empty()
            || value.len() > 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return None;
        }
        if !result.iter().any(|v| v == value) {
            result.push(value.to_owned());
        }
    }
    Some(result)
}
/// Exact IDs only, even if the provider exposes a single differently named model.
pub(super) fn selected(catalog: &Value, id: &str) -> Option<ModelDetails> {
    let entries = catalog
        .get("data")
        .or_else(|| catalog.get("models"))?
        .as_array()?;
    let entry = entries
        .iter()
        .find(|entry| entry["id"].as_str() == Some(id))?;
    let own = &entry["h_studio"];
    let mut details = if own["schema_version"] == 1 {
        serde_json::from_value::<ModelDetails>(own["model"].clone()).unwrap_or_default()
    } else {
        ModelDetails::default()
    };
    // Identity is declared through the versioned extension, never a display name.
    details.provider = if own["schema_version"] == 1 && own["model"].is_object() {
        let mut identity = crate::model_api::ProviderIdentity { id: "h-studio".into(), protocol_version: 1, features: vec![] };
        if own["provider"]["id"] == "h-studio" && own["provider"]["protocolVersion"] == 1 {
            identity.features = own["provider"]["features"].as_array().into_iter().flatten().filter_map(Value::as_str)
                .filter(|value| value.len() <= 64 && value.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
                .take(32).map(str::to_owned).collect();
        }
        Some(identity)
    } else { Some(crate::model_api::ProviderIdentity { id: "openai-compatible".into(), protocol_version: 0, features: vec![] }) };
    // Effective runtime context always takes precedence over a training maximum.
    details.context_tokens = context(entry.get("context_length"))
        .or_else(|| context(entry.get("context_window")))
        .or_else(|| context(entry.get("max_model_len")))
        .or_else(|| context(entry.pointer("/meta/n_ctx")))
        .or(details
            .context_tokens
            .filter(|n| (1024..=16_777_216).contains(n)));
    details.model_context_tokens =
        positive(entry.pointer("/meta/n_ctx_train")).or(details.model_context_tokens);
    if details.context_tokens.is_none() {
        details.context_tokens = details
            .model_context_tokens
            .and_then(|n| context(Some(&Value::from(n))));
    }
    details.parameter_count = positive(entry.pointer("/meta/n_params")).or(details.parameter_count);
    details.architecture = text(entry.pointer("/meta/architecture")).or(details.architecture);
    let caps = &entry["capabilities"];
    let get_bool = |snake: &str, camel: &str| {
        caps.get(snake)
            .or_else(|| caps.get(camel))
            .and_then(Value::as_bool)
    };
    let cap = &mut details.capabilities;
    cap.reasoning = get_bool("reasoning", "reasoning").or(cap.reasoning);
    cap.tool_calls = get_bool("tool_calls", "toolCalls").or(cap.tool_calls);
    cap.thinking_toggle = get_bool("thinking_toggle", "thinkingToggle").or(cap.thinking_toggle);
    cap.reasoning_effort = get_bool("reasoning_effort", "reasoningEffort").or(cap.reasoning_effort);
    let reasoning_disabled = cap.reasoning == Some(false);
    let effort_disabled = cap.reasoning_effort == Some(false);
    cap.reasoning_effort_levels = levels(entry.get("reasoning_effort_levels"))
        .or_else(|| {
            levels(
                caps.get("reasoning_effort_levels")
                    .or_else(|| caps.get("reasoningEffortLevels")),
            )
        })
        .or_else(|| {
            levels(
                serde_json::to_value(&cap.reasoning_effort_levels)
                    .ok()
                    .as_ref(),
            )
        });
    cap.reasoning_effort_default = text(entry.get("reasoning_effort_default"))
        .or_else(|| {
            text(
                caps.get("reasoning_effort_default")
                    .or_else(|| caps.get("reasoningEffortDefault")),
            )
        })
        .or(cap.reasoning_effort_default.clone())
        .filter(|level| {
            cap.reasoning_effort_levels
                .as_ref()
                .is_some_and(|levels| levels.contains(level))
        });
    if cap
        .reasoning_effort_levels
        .as_ref()
        .is_some_and(|levels| !levels.is_empty())
    {
        cap.reasoning_effort = Some(true);
        cap.reasoning = Some(true);
    }
    if reasoning_disabled || effort_disabled {
        cap.reasoning_effort_levels = None;
        cap.reasoning_effort_default = None;
        cap.reasoning_effort = Some(false);
        if reasoning_disabled {
            cap.reasoning = Some(false);
        }
    }
    if let Some(supported) = entry["supported_parameters"].as_array() {
        if supported.iter().any(|v| v == "reasoning") {
            cap.reasoning.get_or_insert(true);
        }
        if supported.iter().any(|v| v == "tools") {
            cap.tool_calls.get_or_insert(true);
        }
    }
    cap.source = "provider".into();
    // Untrusted strings/number fields never become executable options.
    details.architecture = text(
        details
            .architecture
            .as_ref()
            .map(|v| Value::String(v.clone()))
            .as_ref(),
    );
    details.quantization = text(
        details
            .quantization
            .as_ref()
            .map(|v| Value::String(v.clone()))
            .as_ref(),
    );
    let defaults = &mut details.defaults;
    defaults.temperature = defaults
        .temperature
        .filter(|n| n.is_finite() && (0.0..=10.0).contains(n));
    defaults.top_p = defaults
        .top_p
        .filter(|n| n.is_finite() && (0.0..=1.0).contains(n));
    defaults.top_k = defaults.top_k.filter(|n| *n <= 1_000_000);
    defaults.min_p = defaults
        .min_p
        .filter(|n| n.is_finite() && (0.0..=1.0).contains(n));
    defaults.repeat_penalty = defaults
        .repeat_penalty
        .filter(|n| n.is_finite() && (0.0..=100.0).contains(n));
    defaults.source = if defaults.temperature.is_some()
        || defaults.top_p.is_some()
        || defaults.top_k.is_some()
        || defaults.min_p.is_some()
        || defaults.repeat_penalty.is_some()
    {
        "provider"
    } else {
        "unavailable"
    }
    .into();
    if details.context_tokens.is_none()
        && details.provider.as_ref().is_none_or(|provider| provider.id != "h-studio")
        && details.model_context_tokens.is_none()
        && cap.reasoning.is_none()
        && cap.tool_calls.is_none()
        && cap.thinking_toggle.is_none()
        && cap.reasoning_effort_levels.is_none()
        && details.architecture.is_none()
        && details.parameter_count.is_none()
        && details.defaults.source == "unavailable"
    {
        return None;
    }
    Some(details)
}
