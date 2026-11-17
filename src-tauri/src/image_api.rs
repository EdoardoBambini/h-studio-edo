//! OpenAI-style image generation on the same authorized gateway as text models.
use crate::{
    downloads::images,
    image_tasks::{self, ImageExecutor, ImageSize},
    model_api::ProviderIdentity,
};
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{Response, StatusCode},
    response::IntoResponse,
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use tokio::sync::watch;

pub(crate) const GENERATIONS_PATH: &str = "/v1/images/generations";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationRequest {
    model: String,
    prompt: String,
    size: Option<String>,
    n: Option<u32>,
    response_format: Option<String>,
    quality: Option<String>,
    #[serde(rename = "user")]
    _user: Option<String>,
}

impl GenerationRequest {
    fn validate(&self) -> Result<Option<ImageSize>, String> {
        if self.model.is_empty() || self.model.len() > 160 {
            return Err("Choose an image model with API access enabled.".into());
        }
        crate::image_generation::validate_prompt(&self.prompt)?;
        if self.n.is_some_and(|n| n != 1) {
            return Err("Image generation supports one image per request.".into());
        }
        if self
            .response_format
            .as_deref()
            .is_some_and(|format| format != "b64_json")
        {
            return Err("Use b64_json for the image response format.".into());
        }
        if self
            .quality
            .as_deref()
            .is_some_and(|quality| !matches!(quality, "auto" | "standard"))
        {
            return Err("Choose the output dimensions with size. Supported quality values are auto and standard.".into());
        }
        let Some(size) = self.size.as_deref().filter(|size| *size != "auto") else {
            return Ok(None);
        };
        let invalid = "Use size in WIDTHxHEIGHT format, such as 1024x1024.";
        let (width, height) = size.split_once('x').ok_or(invalid)?;
        let size = ImageSize {
            width: width.parse().map_err(|_| invalid)?,
            height: height.parse().map_err(|_| invalid)?,
        };
        size.validate()?;
        Ok(Some(size))
    }
}

pub(crate) async fn append_catalog(executor: ImageExecutor, catalog: &mut Value, private: bool) {
    let Some(rows) = catalog["data"].as_array_mut() else {
        return;
    };
    let entries = tauri::async_runtime::spawn_blocking(move || catalog_entries_with_visibility(&executor, private)).await;
    if let Ok(Ok(entries)) = entries {
        rows.extend(entries);
    }
}

fn catalog_entries_with_visibility(executor: &ImageExecutor, private: bool) -> Result<Vec<Value>, String> {
    let settings = executor.settings()?;
    if !settings
        .image_profiles
        .iter()
        .any(|profile| private || profile.enabled)
        || !executor.runtime_available()
    {
        return Ok(vec![]);
    }
    // Several aliases can select the same model. Verify its installed receipt
    // once per catalogue request, and never return local file paths.
    let mut resolved = HashMap::new();
    let mut entries = Vec::new();
    for profile in settings
        .image_profiles
        .iter()
        .filter(|profile| private || profile.enabled)
    {
        let model = resolved
            .entry(&profile.image_model_id)
            .or_insert_with(|| images::library_resolve(&settings, &profile.image_model_id).ok());
        let Some(model) = model else {
            continue;
        };
        let name = if profile.name.is_empty() {
            &model.name
        } else {
            &profile.name
        };
        let identity = ProviderIdentity {
            features: vec!["image-generations".into()],
            ..ProviderIdentity::hstudio()
        };
        let capabilities =
            json!({"image_input":false,"image_output":true,"tool_calls":false,"reasoning":false});
        entries.push(json!({
            "id":profile.api_alias,
            "object":"model",
            "created":chrono::Utc::now().timestamp(),
            "owned_by":"h-studio",
            "name":name,
            "architecture":{"input_modalities":["text"],"output_modalities":["image"]},
            "capabilities":capabilities,
            "h_studio":{
                "configuration_id":profile.id,"schema_version":1,"provider":identity,
                "model":{
                    "capabilities":{"imageInput":false,"imageOutput":true,"toolCalls":false,"reasoning":false},
                    "imageSize":profile.image_size.unwrap_or(ImageSize {width:model.width,height:model.height})
                }
            }
        }));
    }
    Ok(entries)
}

fn error(status: StatusCode, kind: &str, message: &str) -> Response<Body> {
    (
        status,
        Json(json!({"error":{"message":message,"type":kind}})),
    )
        .into_response()
}

pub(crate) async fn generate(executor: Option<ImageExecutor>, request: Request, private: bool, expected_profile_id: Option<String>) -> Response<Body> {
    let Some(executor) = executor else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "server_error",
            "Image generation is unavailable.",
        );
    };
    let bytes = match tokio::time::timeout(
        Duration::from_secs(30),
        to_bytes(request.into_body(), 64 * 1024),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        _ => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "invalid_request_error",
                "Image request exceeds the body limit or timed out.",
            )
        }
    };
    let Ok(request) = serde_json::from_slice::<GenerationRequest>(&bytes) else {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "Invalid image generation request.",
        );
    };
    let size = match request.validate() {
        Ok(size) => size,
        Err(message) => return error(StatusCode::BAD_REQUEST, "invalid_request_error", &message),
    };
    let Ok(settings) = executor.settings() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "server_error",
            "Image model settings are unavailable.",
        );
    };
    let profile = if private { settings.image_profiles.iter().find(|profile| profile.api_alias == request.model) }
        else { image_tasks::enabled_profile(&settings, &request.model) };
    let Some(profile) = profile else {
        return error(
            StatusCode::NOT_FOUND,
            "model_not_found",
            "This image model is unavailable through this API.",
        );
    };
    if expected_profile_id.as_deref().is_some_and(|id| profile.id != id) {
        return error(StatusCode::NOT_FOUND, "model_not_found", "The selected image model configuration changed. Send the message again.");
    }
    let profile_id = profile.id.clone();
    let id = profile.image_model_id.clone();
    let model =
        tauri::async_runtime::spawn_blocking(move || images::library_resolve(&settings, &id)).await;
    let model = match model {
        Ok(Ok(model)) => model,
        Ok(Err(message)) => return error(StatusCode::NOT_FOUND, "model_not_found", &message),
        Err(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "server_error",
                "Image model storage is unavailable.",
            )
        }
    };

    // The task is scoped to this request. Dropping it releases image admission
    // and kills the engine child through its kill-on-drop handle.
    let (_cancel, mut receiver) = watch::channel(false);
    match image_tasks::generate(&executor, &request.model, model, request.prompt,
        None, size, !private, Some(profile_id), &mut receiver, |_, _, _| {}).await {
        Ok(bytes) => Json(json!({"created":chrono::Utc::now().timestamp(),"data":[{"b64_json":STANDARD.encode(bytes)}]})).into_response(),
        Err(message) => error(StatusCode::SERVICE_UNAVAILABLE, "server_error", &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_text_provider_serves_image_route_and_rejects_disabled_models() {
        let data = std::env::temp_dir().join(format!("hstudio-image-api-{}", uuid::Uuid::new_v4()));
        let core = crate::CoreState::new(data.clone(), data.join("resources")).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let api = crate::model_api::ApiServer::start_empty(listener).unwrap();
        api.set_image_executor(ImageExecutor::from_core(&core));
        core.settings
            .lock()
            .unwrap()
            .image_profiles
            .push(crate::settings::ImageProfile {
                image_size: None, id: "image-profile".into(),
                api_alias: "disabled".into(),
                name: "Disabled".into(),
                image_model_id: "a".repeat(64),
                enabled: false,
                is_default: false,
            });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("{endpoint}{GENERATIONS_PATH}"))
            .json(&json!({"model":"disabled","prompt":"A coast at dawn"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["type"],
            "model_not_found"
        );
        let response = client
            .post(format!("{endpoint}{GENERATIONS_PATH}"))
            .json(&json!({"model":"disabled","prompt":"A coast at dawn","size":"100x100"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let models = client
            .get(format!("{endpoint}/v1/models"))
            .send()
            .await
            .unwrap();
        assert_eq!(models.json::<Value>().await.unwrap()["data"], json!([]));
        drop(api);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn validates_image_api_dimensions_and_output() {
        let parse = |extra: Value| {
            let mut request = json!({"model":"example","prompt":"Coast at dawn"});
            request
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<GenerationRequest>(request)
                .unwrap()
                .validate()
        };
        assert!(parse(json!({})).unwrap().is_none());
        let size = parse(json!({"size":"1024x576","n":1,"response_format":"b64_json"}))
            .unwrap()
            .unwrap();
        assert_eq!((size.width, size.height), (1024, 576));
        assert!(parse(json!({"size":"999x800"})).is_err());
        assert!(parse(json!({"n":2})).is_err());
        assert!(parse(json!({"prompt":"x".repeat(4097)})).is_err());
        assert!(parse(json!({"response_format":"url"})).is_err());
    }
}
