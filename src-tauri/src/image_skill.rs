//! A private image-generation connection for text-model tools. Only redacted
//! configuration crosses the UI boundary; credentials never enter a prompt.
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use reqwest::header::{HeaderValue, AUTHORIZATION, LOCATION};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

const MAX_CONFIG_BYTES: u64 = 32 * 1024;
const GENERATION_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_RESPONSE_BYTES: usize =
    crate::agent_images::MAX_ARTIFACT_BYTES.div_ceil(3) * 4 + 64 * 1024;
static STORE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImageGenerationSource {
    #[default]
    Local,
    Remote,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenerationSkillConfig {
    pub source: ImageGenerationSource,
    pub local_profile_id: String,
    pub remote_url: String,
    #[serde(default)]
    pub remote_model: String,
    pub has_api_key: bool,
}

impl ImageGenerationSkillConfig {
    pub fn is_configured(&self) -> bool {
        match self.source {
            ImageGenerationSource::Local => !self.local_profile_id.is_empty(),
            ImageGenerationSource::Remote => !self.remote_url.is_empty(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageGenerationSkillInput {
    pub source: ImageGenerationSource,
    pub local_profile_id: String,
    pub remote_url: String,
    #[serde(default)]
    pub remote_model: String,
    /// Omission preserves the secret only while the full endpoint is unchanged.
    pub api_key: Option<String>,
    #[serde(default)]
    pub remove_api_key: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedConfig {
    source: ImageGenerationSource,
    local_profile_id: String,
    remote_url: String,
    #[serde(default)]
    remote_model: String,
    #[serde(default)]
    api_key: String,
}

impl SavedConfig {
    fn public(&self) -> ImageGenerationSkillConfig {
        ImageGenerationSkillConfig {
            source: self.source,
            local_profile_id: self.local_profile_id.clone(),
            remote_url: self.remote_url.clone(),
            remote_model: self.remote_model.clone(),
            has_api_key: !self.api_key.is_empty(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        clean_text(&self.local_profile_id, "local image configuration", 256)?;
        clean_text(&self.remote_model, "remote image model", 512)?;
        if !self.remote_url.is_empty() {
            normalize_endpoint(&self.remote_url)?;
        }
        if self.source == ImageGenerationSource::Remote && self.remote_url.is_empty() {
            return Err("Enter the full image generation URL".into());
        }
        authorization(&self.api_key)?;
        Ok(())
    }
}

fn clean_text(value: &str, label: &str, maximum: usize) -> Result<(), String> {
    if value.len() > maximum || value.chars().any(char::is_control) {
        return Err(format!("Enter a valid {label}"));
    }
    Ok(())
}

fn normalize_endpoint(value: &str) -> Result<String, String> {
    if value.len() > 4096 {
        return Err("The image generation URL is too long".into());
    }
    // Keep the connection policy consistent with external chat providers:
    // private literal IPs/localhost may use HTTP; other hosts require TLS.
    let url = Url::parse(value.trim()).map_err(|_| "Enter a complete image generation URL")?;
    // Use the shared transport validation without its chat-specific path
    // normalization. A dedicated gateway may serve images at any POST path.
    let mut transport = url.clone();
    transport.set_path("/");
    crate::agent_providers::normalize_base_url(transport.as_str())?;
    Ok(url.into())
}

fn authorization(key: &str) -> Result<Option<HeaderValue>, String> {
    if key.is_empty() {
        return Ok(None);
    }
    if key.len() > 16 * 1024 || key.chars().any(char::is_control) {
        return Err("Enter a valid image provider API key".into());
    }
    let mut value = HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| "Enter a valid image provider API key")?;
    value.set_sensitive(true);
    Ok(Some(value))
}

fn directory(data: &Path) -> Result<PathBuf, String> {
    let directory = data.join("agent");
    crate::agent_providers::private_directory(&directory)?;
    Ok(directory)
}

fn read_saved(data: &Path) -> Result<SavedConfig, String> {
    let path = directory(data)?.join("image-generation.json");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SavedConfig::default())
        }
        Err(_) => return Err("Cannot inspect image generation settings".into()),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Image generation settings must be an ordinary file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("Image generation settings cannot use a reparse point".into());
        }
    }
    if metadata.len() > MAX_CONFIG_BYTES {
        return Err("Image generation settings exceed their size limit".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(&path)
        .map_err(|_| "Cannot read image generation settings")?;
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot inspect image generation settings")?;
    if !metadata.is_file() || metadata.len() > MAX_CONFIG_BYTES {
        return Err("Invalid image generation settings file".into());
    }
    crate::agent_providers::protect_path(&path, false)?;
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read image generation settings")?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err("Image generation settings exceed their size limit".into());
    }
    let saved: SavedConfig = serde_json::from_slice(&bytes)
        .map_err(|_| "Cannot read saved image generation settings")?;
    saved.validate()?;
    Ok(saved)
}

pub fn get(data: &Path) -> Result<ImageGenerationSkillConfig, String> {
    let _guard = STORE
        .lock()
        .map_err(|_| "Image generation settings are busy")?;
    Ok(read_saved(data)?.public())
}

pub fn save(
    data: &Path,
    input: ImageGenerationSkillInput,
) -> Result<ImageGenerationSkillConfig, String> {
    let _guard = STORE
        .lock()
        .map_err(|_| "Image generation settings are busy")?;
    let previous = read_saved(data)?;
    let remote_url = if input.remote_url.trim().is_empty() {
        String::new()
    } else {
        normalize_endpoint(&input.remote_url)?
    };
    let same_endpoint = previous.remote_url == remote_url;
    let saved = SavedConfig {
        source: input.source,
        local_profile_id: input.local_profile_id.trim().to_owned(),
        remote_url,
        remote_model: input.remote_model.trim().to_owned(),
        api_key: if input.remove_api_key {
            String::new()
        } else {
            input.api_key.unwrap_or_else(|| {
                if same_endpoint {
                    previous.api_key
                } else {
                    String::new()
                }
            })
        },
    };
    saved.validate()?;
    let bytes =
        serde_json::to_vec(&saved).map_err(|_| "Cannot serialize image generation settings")?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err("Image generation settings exceed their size limit".into());
    }
    let directory = directory(data)?;
    let temporary = directory.join(format!("image-generation-{}.tmp", Uuid::new_v4()));
    let result = (|| -> Result<(), String> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|_| "Cannot write image generation settings")?;
        crate::agent_providers::protect_path(&temporary, false)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Cannot save image generation settings")?;
        fs::rename(&temporary, directory.join("image-generation.json"))
            .map_err(|_| "Cannot replace image generation settings".into())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result?;
    Ok(saved.public())
}

/// Neither target nor connection credentials are serializable or printable.
pub enum ImageGenerationTarget {
    Local { profile_id: String },
    Remote(RemoteImageTarget),
}

pub struct RemoteImageTarget {
    endpoint: String,
    model: String,
    authorization: Option<HeaderValue>,
}

#[cfg(test)]
pub fn target(data: &Path) -> Result<ImageGenerationTarget, String> {
    snapshot(data).map(|(_, target)| target)
}

/// Freeze the visible approval identity and its private target from one read.
/// Callers must keep this target through approval instead of reading it again.
pub fn snapshot(
    data: &Path,
) -> Result<(ImageGenerationSkillConfig, ImageGenerationTarget), String> {
    let _guard = STORE
        .lock()
        .map_err(|_| "Image generation settings are busy")?;
    let saved = read_saved(data)?;
    let config = saved.public();
    if !config.is_configured() {
        return Err("Configure Image generation in Skills before generating an image".into());
    }
    let target = match saved.source {
        ImageGenerationSource::Local => ImageGenerationTarget::Local {
            profile_id: saved.local_profile_id,
        },
        ImageGenerationSource::Remote => ImageGenerationTarget::Remote(RemoteImageTarget {
            endpoint: saved.remote_url,
            model: saved.remote_model,
            authorization: authorization(&saved.api_key)?,
        }),
    };
    Ok((config, target))
}

pub struct GeneratedImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub extension: String,
}

fn cancelled(cancel: &watch::Receiver<bool>) -> Result<(), String> {
    if *cancel.borrow() {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}

pub async fn remote_generate(
    target: &RemoteImageTarget,
    prompt: &str,
    size: Option<(u32, u32)>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<GeneratedImage, String> {
    cancelled(cancel)?;
    if prompt.trim().is_empty() || prompt.len() > 32 * 1024 || prompt.contains('\0') {
        return Err("Enter an image prompt of up to 32 KiB".into());
    }
    let mut body = serde_json::json!({ "prompt": prompt, "n": 1 });
    if !target.model.is_empty() {
        body["model"] = target.model.clone().into();
    }
    if let Some((width, height)) = size {
        if !(64..=4096).contains(&width) || !(64..=4096).contains(&height) {
            return Err("Image dimensions must be between 64 and 4096 pixels".into());
        }
        body["size"] = format!("{width}x{height}").into();
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(GENERATION_TIMEOUT)
        .build()
        .map_err(|_| "Cannot initialize the image provider connection")?;
    // One deadline covers submission, response streaming and any result fetch.
    let exchange_cancel = cancel.clone();
    tokio::select! {
        _ = async { let _ = cancel.wait_for(|value| *value).await; } => Err("Cancelled".into()),
        result = tokio::time::timeout(GENERATION_TIMEOUT, remote_exchange(&client, target, body, exchange_cancel)) => {
            result.map_err(|_| "Image generation took too long; check the provider before retrying")?
        }
    }
}

async fn remote_exchange(
    client: &reqwest::Client,
    target: &RemoteImageTarget,
    body: serde_json::Value,
    mut cancel: watch::Receiver<bool>,
) -> Result<GeneratedImage, String> {
    let mut request = client.post(&target.endpoint).json(&body);
    if let Some(value) = &target.authorization {
        request = request.header(AUTHORIZATION, value);
    }
    let response = tokio::select! {
        _ = cancel.changed() => return Err("Cancelled".into()),
        response = request.send() => response.map_err(|error| if error.is_timeout() {
            "Image generation took too long; check the provider before retrying"
        } else { "Cannot connect to the image provider" })?,
    };
    if !response.status().is_success() {
        return Err(provider_status(response.status()));
    }
    let bytes = response_bytes(response, MAX_RESPONSE_BYTES, &mut cancel).await?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "The image provider returned invalid JSON")?;
    if value.get("error").is_some_and(|value| !value.is_null()) {
        return Err(
            "The image provider reported a generation error; check its account or logs".into(),
        );
    }
    let data = value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .filter(|data| data.len() == 1)
        .ok_or("The image provider must return exactly one image")?;
    let image = &data[0];
    let bytes = if let Some(encoded) = image.get("b64_json").and_then(serde_json::Value::as_str) {
        if encoded.len() > crate::agent_images::MAX_ARTIFACT_BYTES.div_ceil(3) * 4 {
            return Err("The generated image exceeds the 10 MiB attachment limit".into());
        }
        STANDARD
            .decode(encoded)
            .map_err(|_| "The image provider returned invalid image data")?
    } else if let Some(url) = image.get("url").and_then(serde_json::Value::as_str) {
        download_result(url, &mut cancel).await?
    } else {
        return Err("The image provider returned no image data or image URL".into());
    };
    generated_image(bytes)
}

fn provider_status(status: reqwest::StatusCode) -> String {
    // Provider error bodies can echo prompts or credentials. Keep them private.
    match status.as_u16() {
        400 | 422 => "The image provider rejected the request; verify its model ID, prompt and size in Image generation settings".into(),
        401 => "The image provider rejected the API key".into(),
        403 => "The image provider denied access to this model".into(),
        429 => "The image provider reached its usage or rate limit".into(),
        _ => format!("The image provider returned HTTP {}", status.as_u16()),
    }
}

fn validate_result_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "The image provider returned an invalid image URL")?;
    if value.len() > 16 * 1024
        || url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || url.fragment().is_some()
    {
        return Err(
            "Generated image downloads require public HTTPS URLs on port 443 without credentials"
                .into(),
        );
    }
    // DNS answers and literal addresses are checked and pinned by the existing
    // public HTTPS client. Never reuse the authenticated generation client.
    Ok(url)
}

async fn download_result(
    value: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    download_result_with(value, cancel, |url, mut cancel| async move {
        crate::agent::public_https_client(&url, &mut cancel).await
    })
    .await
}

async fn download_result_with<F, Fut>(
    value: &str,
    cancel: &mut watch::Receiver<bool>,
    mut client_for_url: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(Url, watch::Receiver<bool>) -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Client, String>>,
{
    let mut url = validate_result_url(value)?;
    for _ in 0..5 {
        cancelled(cancel)?;
        let client = client_for_url(url.clone(), cancel.clone()).await?;
        let response = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            response = client.get(url.clone()).send() => response.map_err(|_| "Cannot download the generated image")?,
        };
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or("The image download returned an invalid redirect")?;
            let next = url
                .join(location)
                .map_err(|_| "The image download returned an invalid redirect")?;
            url = validate_result_url(next.as_str())?;
            continue;
        }
        if !response.status().is_success() {
            return Err(format!(
                "The generated image download returned HTTP {}",
                response.status().as_u16()
            ));
        }
        return response_bytes(response, crate::agent_images::MAX_ARTIFACT_BYTES, cancel).await;
    }
    Err("The generated image download redirected too many times".into())
}

async fn response_bytes(
    response: reqwest::Response,
    limit: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err("The image provider response exceeds its size limit".into());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else {
            return Ok(bytes);
        };
        let chunk = chunk.map_err(|_| "Cannot read the image provider response")?;
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err("The image provider response exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
}

fn generated_image(bytes: Vec<u8>) -> Result<GeneratedImage, String> {
    if bytes.is_empty() || bytes.len() > crate::agent_images::MAX_ARTIFACT_BYTES {
        return Err("The generated image must be no larger than 10 MiB".into());
    }
    let mime_type = crate::agent_images::mime_type(&bytes);
    let extension = match mime_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => return Err("The image provider returned an unsupported image format".into()),
    };
    Ok(GeneratedImage {
        bytes,
        mime_type: mime_type.into(),
        extension: extension.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, response::IntoResponse};
    use serde_json::json;
    use std::sync::Arc;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("hstudio-image-skill-{}", Uuid::new_v4())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn input(endpoint: &str) -> ImageGenerationSkillInput {
        ImageGenerationSkillInput {
            source: ImageGenerationSource::Remote,
            local_profile_id: String::new(),
            remote_url: endpoint.into(),
            remote_model: "test-image-model".into(),
            api_key: Some("test-private-api-key".into()),
            remove_api_key: false,
        }
    }

    #[test]
    fn private_config_round_trips_with_redacted_credentials_and_endpoint_binding() {
        let root = Temp::new();
        let initial = get(&root.0).unwrap();
        assert_eq!(initial.source, ImageGenerationSource::Local);
        assert!(!initial.is_configured());
        assert!(target(&root.0).is_err());
        let endpoint = "https://images.example/v1/images/generations";
        let saved = save(&root.0, input(endpoint)).unwrap();
        assert!(saved.is_configured());
        assert!(saved.has_api_key);
        let public = serde_json::to_string(&saved).unwrap();
        assert!(!public.contains("test-private-api-key"));
        assert!(!public.contains("\"apiKey\""));
        assert!(public.contains("\"hasApiKey\":true"));
        assert!(get(&root.0).unwrap().has_api_key);
        let ImageGenerationTarget::Remote(remote) = target(&root.0).unwrap() else {
            panic!("wrong target");
        };
        assert_eq!(remote.authorization.unwrap(), "Bearer test-private-api-key");

        let mut update = input(endpoint);
        update.api_key = None;
        assert!(save(&root.0, update).unwrap().has_api_key);
        let mut update = input("https://images.example/another/images/generations");
        update.api_key = None;
        assert!(!save(&root.0, update).unwrap().has_api_key);
        let mut update = input("https://different.example/v1/images/generations");
        update.api_key = None;
        assert!(!save(&root.0, update).unwrap().has_api_key);
        save(&root.0, input(endpoint)).unwrap();
        let mut update = input(endpoint);
        update.api_key = None;
        update.remove_api_key = true;
        assert!(!save(&root.0, update).unwrap().has_api_key);

        let mut local = input(endpoint);
        local.source = ImageGenerationSource::Local;
        local.local_profile_id = "configuration-id".into();
        let local = save(&root.0, local).unwrap();
        assert!(local.is_configured());
        assert!(
            matches!(target(&root.0).unwrap(), ImageGenerationTarget::Local {profile_id} if profile_id == "configuration-id")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(root.0.join("agent"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(root.0.join("agent/image-generation.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn validates_urls_models_keys_and_saved_data_without_replacing_good_config() {
        let root = Temp::new();
        let endpoint = "https://images.example/v1/images/generations";
        save(&root.0, input(endpoint)).unwrap();
        for endpoint in [
            "http://images.example/v1/images/generations",
            "https://key:secret@images.example/v1/images/generations",
            "https://images.example/v1/images/generations?api-key=secret",
            "https://images.example/v1/images/generations#part",
            "https://images.example:0/v1/images/generations",
            "file:///tmp/images/generations",
            "",
        ] {
            assert!(
                save(&root.0, input(endpoint)).is_err(),
                "accepted {endpoint}"
            );
        }
        for endpoint in [
            "http://localhost:8000/v1/images/generations",
            "http://127.0.0.1:8000/v1/images/generations",
            "http://192.168.1.5:8000/v1/images/generations",
            "http://[::1]:8000/v1/images/generations",
            "https://images.example/v1/images/generations/",
            "https://images.example/generate",
            "https://images.example/",
        ] {
            assert!(normalize_endpoint(endpoint).is_ok(), "rejected {endpoint}");
        }
        for endpoint in [
            "https://images.example/",
            "https://images.example/custom/render",
            "https://images.example/v1",
        ] {
            assert_eq!(normalize_endpoint(endpoint).unwrap(), endpoint);
        }
        let mut invalid = input(endpoint);
        invalid.api_key = Some("secret\r\nAuthorization: other".into());
        assert!(save(&root.0, invalid).is_err());
        let mut invalid = input(endpoint);
        invalid.api_key = Some("x".repeat(16 * 1024 + 1));
        assert!(save(&root.0, invalid).is_err());
        let mut invalid = input(endpoint);
        invalid.remote_model = "model\nother".into();
        assert!(save(&root.0, invalid).is_err());
        assert_eq!(get(&root.0).unwrap().remote_url, endpoint);
        assert!(get(&root.0).unwrap().has_api_key);
        assert!(serde_json::from_value::<ImageGenerationSkillInput>(json!({
            "source":"unsupported", "localProfileId":"", "remoteUrl":endpoint, "remoteModel":"model"
        }))
        .is_err());
        fs::write(root.0.join("agent/image-generation.json"), b"{}").unwrap();
        assert!(get(&root.0).is_err());
    }

    #[test]
    fn approval_snapshot_keeps_the_original_source_endpoint_and_secret() {
        let root = Temp::new();
        let endpoint = "https://images.example/v1/images/generations";
        let mut local = input(endpoint);
        local.source = ImageGenerationSource::Local;
        local.local_profile_id = "approved-local-profile".into();
        save(&root.0, local).unwrap();
        let (approved, frozen) = snapshot(&root.0).unwrap();
        save(&root.0, input(endpoint)).unwrap();
        assert_eq!(approved.source, ImageGenerationSource::Local);
        assert!(
            matches!(frozen, ImageGenerationTarget::Local {profile_id} if profile_id == "approved-local-profile")
        );
        assert!(approved != get(&root.0).unwrap());

        let (approved, frozen) = snapshot(&root.0).unwrap();
        let mut replacement = input("https://different.example/v1/images/generations");
        replacement.api_key = Some("replacement-key".into());
        save(&root.0, replacement).unwrap();
        assert_eq!(approved.remote_url, endpoint);
        let ImageGenerationTarget::Remote(frozen) = frozen else {
            panic!("wrong target");
        };
        assert_eq!(frozen.endpoint, endpoint);
        assert_eq!(frozen.authorization.unwrap(), "Bearer test-private-api-key");
        assert!(approved != get(&root.0).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn configuration_storage_refuses_symbolic_links() {
        use std::os::unix::fs::symlink;
        let root = Temp::new();
        let other = Temp::new();
        fs::create_dir_all(&root.0).unwrap();
        fs::create_dir_all(&other.0).unwrap();
        symlink(&other.0, root.0.join("agent")).unwrap();
        assert!(get(&root.0).is_err());
        fs::remove_file(root.0.join("agent")).unwrap();
        fs::create_dir(root.0.join("agent")).unwrap();
        let destination = other.0.join("secret");
        fs::write(&destination, b"private").unwrap();
        symlink(&destination, root.0.join("agent/image-generation.json")).unwrap();
        assert!(get(&root.0).is_err());
        assert!(save(
            &root.0,
            input("https://images.example/v1/images/generations")
        )
        .is_err());
        assert_eq!(fs::read(destination).unwrap(), b"private");
    }

    struct MockProvider {
        endpoint: String,
        calls: Arc<Mutex<Vec<serde_json::Value>>>,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for MockProvider {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    async fn provider(status: StatusCode, bytes: Vec<u8>, delay: Duration) -> MockProvider {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let seen = seen.clone();
            let bytes = bytes.clone();
            async move {
                let path = request.uri().path().to_owned();
                let authorization = request
                    .headers()
                    .get(AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                let body = axum::body::to_bytes(request.into_body(), 64 * 1024)
                    .await
                    .unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                seen.lock()
                    .unwrap()
                    .push(json!({"path":path,"authorization":authorization,"body":body}));
                tokio::time::sleep(delay).await;
                (status, [("content-type", "application/json")], bytes).into_response()
            }
        });
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        MockProvider {
            endpoint: format!("http://{address}/v1/images/generations"),
            calls,
            task,
        }
    }
    fn remote(endpoint: &str) -> RemoteImageTarget {
        RemoteImageTarget {
            endpoint: endpoint.into(),
            model: "fixture-model".into(),
            authorization: authorization("fixture-secret").unwrap(),
        }
    }
    fn png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(2, 2))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[tokio::test]
    async fn remote_generation_posts_to_exact_endpoint_and_returns_one_image() {
        let bytes = png();
        let mock = provider(
            StatusCode::OK,
            json!({"data":[{"b64_json":STANDARD.encode(&bytes)}]})
                .to_string()
                .into_bytes(),
            Duration::ZERO,
        )
        .await;
        let (_tx, mut cancel) = watch::channel(false);
        let output = remote_generate(
            &remote(&mock.endpoint),
            "A quiet lake",
            Some((1024, 576)),
            &mut cancel,
        )
        .await
        .unwrap();
        assert_eq!(output.bytes, bytes);
        assert_eq!(output.mime_type, "image/png");
        assert_eq!(output.extension, "png");
        let calls = mock.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["path"], "/v1/images/generations");
        assert_eq!(calls[0]["authorization"], "Bearer fixture-secret");
        assert_eq!(
            calls[0]["body"],
            json!({"model":"fixture-model","prompt":"A quiet lake","n":1,"size":"1024x576"})
        );
    }

    #[tokio::test]
    async fn remote_endpoint_can_choose_its_default_model() {
        let mock = provider(
            StatusCode::OK,
            json!({"data":[{"b64_json":STANDARD.encode(png())}]})
                .to_string()
                .into_bytes(),
            Duration::ZERO,
        )
        .await;
        let root = Temp::new();
        let mut config = input(&mock.endpoint);
        config.remote_url = mock.endpoint.replace("/v1/images/generations", "/");
        config.remote_model.clear();
        assert!(save(&root.0, config).unwrap().is_configured());
        let ImageGenerationTarget::Remote(target) = target(&root.0).unwrap() else {
            panic!("wrong target");
        };
        let (_tx, mut cancel) = watch::channel(false);
        remote_generate(&target, "prompt", None, &mut cancel)
            .await
            .unwrap();
        let calls = mock.calls.lock().unwrap();
        assert!(calls[0]["body"].get("model").is_none());
        assert_eq!(calls[0]["path"], "/");
    }

    #[tokio::test]
    async fn image_url_downloads_follow_safe_redirects_without_provider_credentials() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let identity = rcgen::generate_simple_self_signed(vec!["images.example".into()]).unwrap();
        let certificate = identity.cert.pem();
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
            certificate.as_bytes().to_vec(),
            identity.signing_key.serialize_pem().into_bytes(),
        )
        .await
        .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let seen = calls.clone();
        let image = png();
        let expected = image.clone();
        let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let calls = seen.clone();
            let image = image.clone();
            async move {
                calls.lock().unwrap().push(json!({
                    "uri": request.uri().to_string(),
                    "hasAuthorization":request.headers().contains_key(AUTHORIZATION),
                    "hasCookie":request.headers().contains_key("cookie"),
                }));
                match request.uri().path() {
                    "/image" => (
                        StatusCode::FOUND,
                        [("location", "/result?signature=private")],
                    )
                        .into_response(),
                    "/blocked" => (
                        StatusCode::FOUND,
                        [("location", "http://127.0.0.1/private")],
                    )
                        .into_response(),
                    "/loop" => (StatusCode::FOUND, [("location", "/loop")]).into_response(),
                    "/oversize" => {
                        vec![b'x'; crate::agent_images::MAX_ARTIFACT_BYTES + 1].into_response()
                    }
                    _ => image.into_response(),
                }
            }
        });
        let task = tokio::spawn(async move {
            axum_server::from_tcp_rustls(listener, tls)
                .unwrap()
                .serve(router.into_make_service())
                .await
                .unwrap();
        });
        let mock = MockProvider {
            endpoint: "https://images.example/image".into(),
            calls,
            task,
        };
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .add_root_certificate(reqwest::Certificate::from_pem(certificate.as_bytes()).unwrap())
            .resolve("images.example", address)
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        let bytes = download_result_with(&mock.endpoint, &mut cancel, |_, _| {
            std::future::ready(Ok(client.clone()))
        })
        .await
        .unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(mock.calls.lock().unwrap().len(), 2);
        assert_eq!(
            mock.calls.lock().unwrap()[1]["uri"],
            "/result?signature=private"
        );
        assert_eq!(generated_image(bytes).unwrap().mime_type, "image/png");

        let error = download_result_with("https://images.example/blocked", &mut cancel, |_, _| {
            std::future::ready(Ok(client.clone()))
        })
        .await
        .unwrap_err();
        assert!(error.contains("public HTTPS"));
        let error = download_result_with("https://images.example/loop", &mut cancel, |_, _| {
            std::future::ready(Ok(client.clone()))
        })
        .await
        .unwrap_err();
        assert!(error.contains("too many times"));
        let error = download_result_with("https://images.example/oversize", &mut cancel, |_, _| {
            std::future::ready(Ok(client.clone()))
        })
        .await
        .unwrap_err();
        assert!(error.contains("size limit"));
        for call in mock.calls.lock().unwrap().iter() {
            assert_eq!(call["hasAuthorization"], false);
            assert_eq!(call["hasCookie"], false);
        }
    }

    #[tokio::test]
    async fn remote_errors_are_bounded_and_do_not_echo_provider_secrets() {
        for (status, body, expected) in [
            (
                StatusCode::UNAUTHORIZED,
                json!({"error":"fixture-secret"}).to_string(),
                "API key",
            ),
            (
                StatusCode::TOO_MANY_REQUESTS,
                json!({"error":"fixture-secret"}).to_string(),
                "rate limit",
            ),
            (
                StatusCode::TEMPORARY_REDIRECT,
                "fixture-secret".into(),
                "HTTP 307",
            ),
            (StatusCode::OK, "fixture-secret".into(), "invalid JSON"),
            (
                StatusCode::OK,
                json!({"error":{"message":"fixture-secret"}}).to_string(),
                "generation error",
            ),
            (
                StatusCode::OK,
                json!({"data":[]}).to_string(),
                "exactly one",
            ),
            (
                StatusCode::OK,
                json!({"data":[{}]}).to_string(),
                "no image data",
            ),
            (
                StatusCode::OK,
                json!({"data":[{"b64_json":"%%%"}]}).to_string(),
                "invalid image data",
            ),
            (
                StatusCode::OK,
                json!({"data":[{"b64_json":STANDARD.encode(b"fixture-secret")}]}).to_string(),
                "unsupported image format",
            ),
            (
                StatusCode::OK,
                json!({"data":[{"url":"http://127.0.0.1/private?token=fixture-secret"}]})
                    .to_string(),
                "public HTTPS",
            ),
            (
                StatusCode::OK,
                json!({"data":[{"url":"https://127.0.0.1/private?token=fixture-secret"}]})
                    .to_string(),
                "private/reserved",
            ),
        ] {
            let mock = provider(status, body.into_bytes(), Duration::ZERO).await;
            let (_tx, mut cancel) = watch::channel(false);
            let error = remote_generate(&remote(&mock.endpoint), "prompt", None, &mut cancel)
                .await
                .err()
                .unwrap();
            assert!(
                error.contains(expected),
                "{error} did not contain {expected}"
            );
            assert!(!error.contains("fixture-secret"));
            assert_eq!(mock.calls.lock().unwrap().len(), 1);
        }
        let mock = provider(
            StatusCode::OK,
            vec![b' '; MAX_RESPONSE_BYTES + 1],
            Duration::ZERO,
        )
        .await;
        let (_tx, mut cancel) = watch::channel(false);
        assert!(
            remote_generate(&remote(&mock.endpoint), "prompt", None, &mut cancel)
                .await
                .err()
                .unwrap()
                .contains("size limit")
        );
    }

    #[tokio::test]
    async fn remote_cancellation_stops_waiting_and_invalid_requests_never_submit() {
        let mock = provider(StatusCode::OK, b"{}".to_vec(), Duration::from_secs(30)).await;
        let (tx, mut cancel) = watch::channel(false);
        let endpoint = mock.endpoint.clone();
        let worker = tokio::spawn(async move {
            remote_generate(&remote(&endpoint), "prompt", None, &mut cancel).await
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            while mock.calls.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        tx.send_replace(true);
        let error = tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap()
            .err()
            .unwrap();
        assert_eq!(error, "Cancelled");
        assert_eq!(mock.calls.lock().unwrap().len(), 1);

        let mock = provider(StatusCode::OK, b"{}".to_vec(), Duration::ZERO).await;
        let (_tx, mut cancel) = watch::channel(false);
        for (prompt, size) in [
            ("", None),
            ("prompt", Some((0, 1024))),
            ("prompt", Some((1024, 8192))),
        ] {
            assert!(
                remote_generate(&remote(&mock.endpoint), prompt, size, &mut cancel)
                    .await
                    .is_err()
            );
        }
        let (_tx, mut cancel) = watch::channel(true);
        assert_eq!(
            remote_generate(&remote(&mock.endpoint), "prompt", None, &mut cancel)
                .await
                .err()
                .unwrap(),
            "Cancelled"
        );
        assert!(mock.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn result_urls_reject_non_public_transports_credentials_and_redirect_destinations() {
        for url in [
            "file:///tmp/image.png",
            "http://example.com/image.png",
            "https://user:secret@example.com/image.png",
            "https://example.com:8443/image.png",
            "https://example.com/image.png#fragment",
        ] {
            assert!(validate_result_url(url).is_err(), "accepted {url}");
        }
        assert!(validate_result_url("https://example.com/result.png?signature=private").is_ok());
    }
}
