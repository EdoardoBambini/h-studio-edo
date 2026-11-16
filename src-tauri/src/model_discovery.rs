//! Metadata lookup for one explicitly selected model. Catalogue neighbours are
//! never imported; no completion, props or load endpoint is called.
use super::SavedModel;
use crate::model_api::{ModelDetails, ProviderIdentity};
use reqwest::header::HeaderMap;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;

enum MetadataResponse {
    Json(Value),
    Unavailable,
    Denied,
}

#[cfg(test)]
#[test]
fn selected_model_distinguishes_image_input_output_and_unknown_metadata() {
    let catalog = json!({"data":[
        {"id":"vision","architecture":{"input_modalities":["text","image"],"output_modalities":["text"]},
            "supported_parameters":["temperature","tools"]},
        {"id":"generator","architecture":{"input_modalities":["text"],"output_modalities":["image"]}},
        {"id":"unknown"}
    ]});
    let vision = selected(&catalog, "vision").unwrap().capabilities;
    assert_eq!(vision.image_input, Some(true));
    assert_eq!(vision.image_output, Some(false));
    assert_eq!(vision.tool_calls, Some(true));
    let generator = selected(&catalog, "generator").unwrap().capabilities;
    assert_eq!(generator.image_input, Some(false));
    assert_eq!(generator.image_output, Some(true));
    assert_eq!(generator.tool_calls, None);
    assert!(selected(&catalog, "unknown").is_none());
}
async fn metadata_response(request: reqwest::RequestBuilder) -> MetadataResponse {
    let Ok(mut response) = request.send().await else {
        return MetadataResponse::Unavailable;
    };
    if matches!(response.status().as_u16(), 401 | 403) {
        return MetadataResponse::Denied;
    }
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > MAX_METADATA_BYTES as u64)
    {
        return MetadataResponse::Unavailable;
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len().saturating_add(chunk.len()) > MAX_METADATA_BYTES {
                    return MetadataResponse::Unavailable;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return MetadataResponse::Unavailable,
        }
    }
    serde_json::from_slice(&bytes)
        .map(MetadataResponse::Json)
        .unwrap_or(MetadataResponse::Unavailable)
}
fn generic_identity() -> ModelDetails {
    ModelDetails {
        provider: Some(ProviderIdentity {
            id: "openai-compatible".into(),
            protocol_version: 0,
            features: vec![],
        }),
        ..Default::default()
    }
}
pub(super) fn is_generic_identity(details: &ModelDetails) -> bool {
    serde_json::to_value(details).ok() == serde_json::to_value(generic_identity()).ok()
}
fn exact_generic_entry(catalog: &Value, id: &str) -> bool {
    let Some(entries) = catalog
        .get("data")
        .or_else(|| catalog.get("models"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    entries
        .iter()
        .filter(|entry| entry["id"].as_str() == Some(id))
        .count()
        == 1
}

pub(super) async fn discover(model: &SavedModel) -> Option<ModelDetails> {
    // Preserve the passive identity result if an optional native metadata API
    // is unavailable or exhausts the shared deadline.
    let mut fallback = None;
    let result = tokio::time::timeout(Duration::from_secs(6), async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .build()
            .ok()?;
        let headers = model.request_headers().ok()?;
        let root = model.base_url.strip_suffix("/v1");
        let mut urls = vec![format!("{}/models", model.base_url)];
        if let Some(root) = root {
            urls.push(format!("{root}/models"));
        }
        for url in urls {
            match metadata_response(client.get(url).headers(headers.clone())).await {
                MetadataResponse::Denied => return None,
                MetadataResponse::Json(value) => {
                    if let Some(details) = selected(&value, &model.model_id) {
                        return Some(details);
                    }
                    if exact_generic_entry(&value, &model.model_id) {
                        fallback = Some(generic_identity());
                    }
                }
                MetadataResponse::Unavailable => {}
            }
        }
        // Retain a reverse-proxy prefix rather than guessing an origin-root API.
        let root = root?;
        match metadata_response(
            client
                .get(format!("{root}/api/v1/models"))
                .headers(headers.clone()),
        )
        .await
        {
            MetadataResponse::Denied => return None,
            MetadataResponse::Json(value) => {
                if let Some(details) = selected_lmstudio(&value, &model.model_id) {
                    return Some(details);
                }
            }
            MetadataResponse::Unavailable => {}
        }
        // Ollama's show is read-only despite POST. Do not call it unless the
        // configured OpenAI endpoint has already confirmed this exact model ID.
        if fallback.is_some() {
            return discover_ollama(&client, &headers, root, &model.model_id, &mut fallback).await;
        }
        None
    })
    .await;
    result.ok().flatten().or(fallback)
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
    let mut matches = entries
        .iter()
        .filter(|entry| entry["id"].as_str() == Some(id));
    let entry = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let own = &entry["h_studio"];
    let mut details = if own["schema_version"] == 1 {
        serde_json::from_value::<ModelDetails>(own["model"].clone()).unwrap_or_default()
    } else {
        ModelDetails::default()
    };
    // Identity is declared through the versioned extension, never a display name.
    details.provider = if own["schema_version"] == 1 && own["model"].is_object() {
        let mut identity = crate::model_api::ProviderIdentity {
            id: "h-studio".into(),
            protocol_version: 1,
            features: vec![],
        };
        if own["provider"]["id"] == "h-studio" && own["provider"]["protocolVersion"] == 1 {
            identity.features = own["provider"]["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|value| {
                    value.len() <= 64
                        && value
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
                .take(32)
                .map(str::to_owned)
                .collect();
        }
        Some(identity)
    } else {
        Some(crate::model_api::ProviderIdentity {
            id: "openai-compatible".into(),
            protocol_version: 0,
            features: vec![],
        })
    };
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
    let modality = |direction: &str| {
        entry["architecture"][direction].as_array()
            .or_else(|| entry[direction].as_array())
            .filter(|values| !values.is_empty() && values.iter().all(Value::is_string))
            .map(|values| values.iter().any(|value| value == "image"))
    };
    cap.image_input = get_bool("image_input", "imageInput")
        .or_else(|| get_bool("vision", "vision"))
        .or_else(|| modality("input_modalities"))
        .or(cap.image_input);
    cap.image_output = get_bool("image_output", "imageOutput")
        .or_else(|| modality("output_modalities"))
        .or(cap.image_output);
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
        && details
            .provider
            .as_ref()
            .is_none_or(|provider| provider.id != "h-studio")
        && details.model_context_tokens.is_none()
        && cap.reasoning.is_none()
        && cap.tool_calls.is_none()
        && cap.image_input.is_none()
        && cap.image_output.is_none()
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

/// Only provider-advertised controls become request options. Boolean thinking
/// controls never become invented low/medium/high reasoning-effort levels.
fn explicit_reasoning(cap: &mut crate::gguf::ModelCapabilities, values: &Value, default: &Value) {
    let Some(values) = values
        .as_array()
        .filter(|values| !values.is_empty() && values.len() <= 16)
    else {
        return;
    };
    let mut names = Vec::new();
    let mut enabled = false;
    let mut disabled = false;
    for value in values {
        match value {
            Value::Bool(value) => {
                if *value {
                    enabled = true;
                } else {
                    disabled = true;
                }
            }
            Value::String(value) if value == "on" => enabled = true,
            Value::String(value) if value == "off" => disabled = true,
            Value::String(_) => {
                let Some(mut name) = levels(Some(&json!([value]))) else {
                    return;
                };
                let name = name.remove(0);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            _ => return,
        }
    }
    if !values.contains(default) {
        return;
    }
    cap.reasoning = Some(enabled || !names.is_empty());
    cap.thinking_toggle = Some(disabled && (enabled || !names.is_empty()));
    cap.reasoning_effort = Some(!names.is_empty());
    cap.reasoning_effort_default = default
        .as_str()
        .filter(|value| names.iter().any(|name| name == value))
        .map(str::to_owned);
    cap.reasoning_effort_levels = (!names.is_empty()).then_some(names);
}

/// Native LM Studio keys and loaded-instance IDs are exact identifiers; display
/// names and neighbouring quantizations are never used as aliases.
pub(super) fn selected_lmstudio(catalog: &Value, id: &str) -> Option<ModelDetails> {
    let rows = catalog["models"].as_array()?;
    let matches = rows
        .iter()
        .filter(|entry| {
            entry["key"].as_str() == Some(id)
                || entry["loaded_instances"]
                    .as_array()
                    .is_some_and(|instances| {
                        instances
                            .iter()
                            .any(|instance| instance["id"].as_str() == Some(id))
                    })
        })
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return None;
    }
    let entry = matches[0];
    let instances = entry["loaded_instances"].as_array();
    let exact = instances
        .into_iter()
        .flatten()
        .filter(|instance| instance["id"].as_str() == Some(id))
        .collect::<Vec<_>>();
    if exact.len() > 1 {
        return None;
    }
    let current_context = if let Some(instance) = exact.first() {
        context(instance.pointer("/config/context_length"))
    } else if entry["key"].as_str() == Some(id) {
        // Multiple instances may use different contexts. Only a single loaded
        // instance is unambiguous when the client selected the model key.
        instances
            .filter(|instances| instances.len() == 1)
            .and_then(|instances| context(instances[0].pointer("/config/context_length")))
    } else {
        None
    };
    let mut details = ModelDetails {
        provider: Some(ProviderIdentity {
            id: "lm-studio".into(),
            protocol_version: 1,
            features: vec![],
        }),
        context_tokens: current_context,
        model_context_tokens: positive(entry.get("max_context_length"))
            .filter(|value| *value <= 16_777_216),
        architecture: text(entry.get("architecture")),
        quantization: text(entry.pointer("/quantization/name")),
        ..Default::default()
    };
    details.capabilities.tool_calls = entry
        .pointer("/capabilities/trained_for_tool_use")
        .and_then(Value::as_bool);
    details.capabilities.image_input = entry.pointer("/capabilities/vision").and_then(Value::as_bool);
    let reasoning = &entry["capabilities"]["reasoning"];
    explicit_reasoning(
        &mut details.capabilities,
        &reasoning["allowed_options"],
        &reasoning["default"],
    );
    details.capabilities.source = "provider".into();
    Some(details)
}

fn configured_ollama_context(parameters: &str) -> Option<u32> {
    let mut values = parameters.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        if parts.next()? != "num_ctx" {
            return None;
        }
        let value = parts.next()?.parse::<u32>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        context(Some(&json!(value)))
    });
    let value = values.next()?;
    values.next().is_none().then_some(value)
}
pub(super) fn selected_ollama(value: &Value) -> Option<ModelDetails> {
    let info = value["model_info"].as_object()?;
    let architecture = text(info.get("general.architecture"));
    let training_context = architecture
        .as_ref()
        .and_then(|architecture| positive(info.get(&format!("{architecture}.context_length"))))
        .filter(|value| *value <= 16_777_216);
    let mut details = ModelDetails {
        provider: Some(ProviderIdentity {
            id: "ollama".into(),
            protocol_version: 1,
            features: vec![],
        }),
        context_tokens: value["parameters"]
            .as_str()
            .and_then(configured_ollama_context),
        model_context_tokens: training_context,
        architecture,
        quantization: text(value.pointer("/details/quantization_level")),
        parameter_count: positive(info.get("general.parameter_count")),
        ..Default::default()
    };
    if let Some(capabilities) = value["capabilities"]
        .as_array()
        .filter(|values| values.iter().all(Value::is_string))
    {
        details.capabilities.tool_calls = Some(capabilities.iter().any(|value| value == "tools"));
        details.capabilities.reasoning = Some(capabilities.iter().any(|value| value == "thinking"));
        details.capabilities.image_input = Some(capabilities.iter().any(|value| value == "vision"));
    }
    explicit_reasoning(
        &mut details.capabilities,
        &value["thinking"]["values"],
        &value["thinking"]["default"],
    );
    details.capabilities.source = "provider".into();
    Some(details)
}
fn ollama_loaded_context(value: &Value, id: &str) -> Option<u32> {
    let rows = value["models"].as_array()?;
    let matches = rows
        .iter()
        .filter(|entry| entry["name"].as_str() == Some(id) || entry["model"].as_str() == Some(id))
        .collect::<Vec<_>>();
    (matches.len() == 1)
        .then(|| context(matches[0].get("context_length")))
        .flatten()
}
async fn discover_ollama(
    client: &reqwest::Client,
    headers: &HeaderMap,
    root: &str,
    id: &str,
    fallback: &mut Option<ModelDetails>,
) -> Option<ModelDetails> {
    let MetadataResponse::Json(value) = metadata_response(
        client
            .post(format!("{root}/api/show"))
            .headers(headers.clone())
            .json(&json!({"model":id,"verbose":false})),
    )
    .await
    else {
        return None;
    };
    let mut details = selected_ollama(&value)?;
    // A slow /api/ps must not discard already verified model capabilities.
    *fallback = Some(details.clone());
    if let MetadataResponse::Json(value) = metadata_response(
        client
            .get(format!("{root}/api/ps"))
            .headers(headers.clone()),
    )
    .await
    {
        if let Some(context) = ollama_loaded_context(&value, id) {
            details.context_tokens = Some(context);
        }
    }
    Some(details)
}
