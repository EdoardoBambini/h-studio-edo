//! Explicitly configured OpenAI-compatible image generation and private chat artifacts.
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

const MAX_IMAGE: usize = 10 * 1024 * 1024;
const MAX_RESPONSE: usize = MAX_IMAGE * 4 / 3 + 1024 * 1024;
static STORE: OnceLock<Mutex<()>> = OnceLock::new();
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedProvider {
    base_url: String,
    model_id: String,
    api_key: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageProvider {
    pub base_url: String,
    pub model_id: String,
    pub has_api_key: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageProviderInput {
    pub base_url: String,
    pub model_id: String,
    pub api_key: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactData {
    pub mime_type: String,
    pub data_base64: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArtifactMetadata {
    session_id: String,
    extension: String,
}
fn config_path(data: &Path) -> PathBuf {
    data.join("agent/image-provider.json")
}
fn ordinary(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "The requested image data is unavailable")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit {
        return Err("Invalid image data file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("Image data cannot use a reparse point".into());
        }
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut bytes = Vec::new();
    options
        .open(path)
        .map_err(|_| "Cannot open image data")?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read image data")?;
    if bytes.len() as u64 > limit {
        return Err("Image data exceeds its size limit".into());
    }
    Ok(bytes)
}
fn load(data: &Path) -> Result<SavedProvider, String> {
    let path = config_path(data);
    if !path.exists() {
        return Ok(SavedProvider::default());
    }
    serde_json::from_slice(&ordinary(&path, 64 * 1024)?)
        .map_err(|_| "The image provider configuration is invalid".into())
}
fn public(saved: SavedProvider) -> ImageProvider {
    ImageProvider {
        base_url: saved.base_url,
        model_id: saved.model_id,
        has_api_key: !saved.api_key.is_empty(),
    }
}
pub fn get(data: &Path) -> Result<ImageProvider, String> {
    let _guard = STORE
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Image settings are busy")?;
    load(data).map(public)
}
fn local_endpoint(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}
fn endpoint(base: &str) -> Result<Url, String> {
    if base.len() > 4096 {
        return Err("The image API base URL is too long".into());
    }
    let url = Url::parse(base).map_err(|_| "Enter an image provider's API base URL")?;
    let local = local_endpoint(&url);
    if !(url.scheme() == "https" || url.scheme() == "http" && local)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || url.port() == Some(0)
    {
        return Err(
            "Use HTTPS, or HTTP on localhost, without credentials, a query or fragment".into(),
        );
    }
    Ok(url)
}
pub fn save(data: &Path, input: ImageProviderInput) -> Result<ImageProvider, String> {
    let _guard = STORE
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Image settings are busy")?;
    let previous = load(data)?;
    let base = input.base_url.trim().trim_end_matches('/').to_owned();
    let model = input.model_id.trim().to_owned();
    if base.is_empty() != model.is_empty() {
        return Err("Enter both an API base URL and an image model ID, or clear both".into());
    }
    if !base.is_empty() {
        endpoint(&base)?;
    }
    if model.len() > 256 || model.contains(['\r', '\n', '\0']) {
        return Err("Use a model ID up to 256 characters".into());
    }
    let key = match input.api_key {
        Some(key) => key,
        None if previous.base_url == base => previous.api_key,
        None => String::new(),
    };
    if key.len() > 16384 || key.contains(['\r', '\n', '\0']) {
        return Err("Invalid API key".into());
    }
    let saved = SavedProvider {
        base_url: base,
        model_id: model,
        api_key: key,
    };
    let directory = data.join("agent");
    crate::agent_providers::private_directory(&directory)?;
    let temporary = directory.join(format!("image-provider-{}.tmp", Uuid::new_v4()));
    let result = (|| {
        write_private(
            &temporary,
            &serde_json::to_vec(&saved).map_err(|_| "Cannot serialize image settings")?,
        )?;
        fs::rename(&temporary, config_path(data))
            .map_err(|_| "Cannot save image provider settings")?;
        Ok(public(saved))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
pub fn configured(data: &Path, internet: bool) -> bool {
    load(data).is_ok_and(|saved| {
        !saved.model_id.is_empty()
            && endpoint(&saved.base_url).is_ok_and(|url| internet || local_endpoint(&url))
    })
}
fn provider_revision(saved: &SavedProvider) -> Result<String, String> {
    if saved.base_url.is_empty() || saved.model_id.is_empty() {
        return Err("Configure Image generation in Skills before using it".into());
    }
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(saved).map_err(|_| "Cannot inspect image settings")?)
    ))
}
pub fn revision(data: &Path) -> Result<String, String> {
    provider_revision(&load(data)?)
}
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Cannot create private image data")?;
    crate::agent_providers::protect_path(path, false)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| "Cannot save image data".into())
}
fn format(bytes: &[u8]) -> Result<(&'static str, &'static str), String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(("png", "image/png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Ok(("jpg", "image/jpeg"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Ok(("webp", "image/webp"))
    } else {
        Err("The image provider did not return a supported PNG, JPEG or WebP image".into())
    }
}
async fn response_bytes(
    response: reqwest::Response,
    limit: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    if !response.status().is_success() {
        return Err(format!(
            "The image provider returned HTTP {}. Check its model, credentials and account limits.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err("The image response exceeds its size limit".into());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {_ = cancel.changed()=>return Err("Cancelled".into()),chunk=stream.next()=>chunk};
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|_| "The image response could not be read")?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err("The image response exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub async fn generate(
    data: &Path,
    session_id: &str,
    prompt: &str,
    size: Option<&str>,
    expected_revision: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    if prompt.trim().is_empty() || prompt.len() > 32000 {
        return Err("Use an image prompt between 1 and 32,000 bytes".into());
    }
    if let Some(size) = size {
        if !matches!(
            size,
            "auto"
                | "256x256"
                | "512x512"
                | "1024x1024"
                | "1024x1536"
                | "1536x1024"
                | "1024x1792"
                | "1792x1024"
        ) {
            return Err("Choose a supported image size".into());
        }
    }
    let saved = load(data)?;
    if provider_revision(&saved)? != expected_revision {
        return Err("The image provider changed while approval was pending. Review the new provider and retry.".into());
    }
    let mut url = endpoint(&saved.base_url)?;
    url.set_path(&format!(
        "{}/images/generations",
        url.path().trim_end_matches('/')
    ));
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| "Cannot create image provider connection")?;
    let mut body = json!({"model":saved.model_id,"prompt":prompt,"n":1});
    if let Some(size) = size {
        body["size"] = json!(size);
    }
    let mut request = client.post(url.clone()).json(&body);
    if !saved.api_key.is_empty() {
        request = request.bearer_auth(&saved.api_key);
    }
    let response = tokio::select! {_ = cancel.changed()=>return Err("Cancelled".into()),response=request.send()=>response.map_err(|_|"Cannot reach the configured image provider")?};
    let bytes = response_bytes(response, MAX_RESPONSE, cancel).await?;
    let response: Value =
        serde_json::from_slice(&bytes).map_err(|_| "The image provider returned invalid JSON")?;
    let image = response["data"]
        .as_array()
        .and_then(|data| data.first())
        .ok_or("The image provider returned no generated image")?;
    let bytes = if let Some(encoded) = image["b64_json"].as_str() {
        if encoded.len() > MAX_RESPONSE {
            return Err("The generated image exceeds 10 MiB".into());
        }
        STANDARD
            .decode(encoded)
            .map_err(|_| "The generated image is not valid base64")?
    } else if let Some(source) = image["url"].as_str() {
        let source =
            Url::parse(source).map_err(|_| "The image provider returned an invalid image URL")?;
        if !source.username().is_empty()
            || source.password().is_some()
            || source.fragment().is_some()
        {
            return Err(
                "The returned image URL includes unsupported credentials or a fragment".into(),
            );
        }
        let download = if source.origin() == url.origin() {
            client.clone()
        } else {
            if source.scheme() != "https" || source.port_or_known_default() != Some(443) {
                return Err("Generated image downloads must use public HTTPS".into());
            }
            crate::agent::public_https_client(&source, cancel).await?
        };
        let response = tokio::select! {_ = cancel.changed()=>return Err("Cancelled".into()),response=download.get(source).send()=>response.map_err(|_|"Cannot download the generated image")?};
        response_bytes(response, MAX_IMAGE, cancel).await?
    } else {
        return Err("The image provider returned neither image data nor an image URL".into());
    };
    if bytes.len() > MAX_IMAGE {
        return Err("The generated image exceeds 10 MiB".into());
    }
    let (extension, mime) = format(&bytes)?;
    Uuid::parse_str(session_id).map_err(|_| "Invalid chat for image storage")?;
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let directory = artifacts_directory(data, true)?;
    let id = Uuid::new_v4().to_string();
    let image_path = directory.join(format!("{id}.{extension}"));
    write_private(&image_path, &bytes)?;
    let metadata = ArtifactMetadata {
        session_id: session_id.into(),
        extension: extension.into(),
    };
    if let Err(error) = write_private(
        &directory.join(format!("{id}.json")),
        &serde_json::to_vec(&metadata).map_err(|_| "Cannot record image metadata")?,
    ) {
        let _ = fs::remove_file(image_path);
        return Err(error);
    }
    Ok(
        json!({"artifactId":id,"mimeType":mime,"fileName":format!("{id}.{extension}"),"url":format!("hstudio-artifact:{id}"),"sizeBytes":bytes.len()}),
    )
}
fn artifacts_directory(data: &Path, create: bool) -> Result<PathBuf, String> {
    for directory in [data.join("agent"), data.join("agent/artifacts")] {
        match fs::symlink_metadata(&directory) {
            Ok(metadata) => {
                if !metadata.is_dir() || metadata.file_type().is_symlink() {
                    return Err("Image storage must use ordinary folders".into());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err("Image storage cannot use a reparse point".into());
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                crate::agent_providers::private_directory(&directory)?;
            }
            Err(_) => return Err("Image storage is unavailable".into()),
        }
    }
    Ok(data.join("agent/artifacts"))
}
fn artifact_id(id: &str) -> Result<(), String> {
    if Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        Ok(())
    } else {
        Err("Invalid image artifact ID".into())
    }
}
pub fn read_artifact(data: &Path, id: &str) -> Result<ArtifactData, String> {
    artifact_id(id)?;
    let directory = artifacts_directory(data, false)?;
    let meta: ArtifactMetadata =
        serde_json::from_slice(&ordinary(&directory.join(format!("{id}.json")), 1024)?)
            .map_err(|_| "Invalid image artifact metadata")?;
    if !matches!(meta.extension.as_str(), "png" | "jpg" | "webp") {
        return Err("Invalid image artifact format".into());
    }
    let bytes = ordinary(
        &directory.join(format!("{id}.{}", meta.extension)),
        MAX_IMAGE as u64,
    )?;
    let (extension, mime) = format(&bytes)?;
    if extension != meta.extension {
        return Err("Image artifact does not match its format".into());
    }
    Ok(ArtifactData {
        mime_type: mime.into(),
        data_base64: STANDARD.encode(bytes),
    })
}
pub fn delete_session_artifacts(data: &Path, session_id: &str) -> Result<(), String> {
    if !data.join("agent/artifacts").exists() {
        return Ok(());
    }
    let directory = artifacts_directory(data, false)?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Cannot inspect this chat's generated images".into()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "Cannot inspect generated image")?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|id| id.to_str()) else {
            continue;
        };
        if artifact_id(id).is_err() {
            continue;
        }
        let meta: ArtifactMetadata = serde_json::from_slice(&ordinary(&path, 1024)?)
            .map_err(|_| "Invalid image artifact metadata")?;
        if meta.session_id == session_id {
            if !matches!(meta.extension.as_str(), "png" | "jpg" | "webp") {
                return Err("Invalid image format".into());
            }
            match fs::remove_file(directory.join(format!("{id}.{}", meta.extension))) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("Cannot delete this chat's generated image".into()),
            }
            fs::remove_file(path).map_err(|_| "Cannot delete image metadata")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::IntoFuture;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hstudio-image-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn input(base: &str, key: Option<&str>) -> ImageProviderInput {
        ImageProviderInput {
            base_url: base.into(),
            model_id: "test-image".into(),
            api_key: key.map(str::to_owned),
        }
    }
    const PNG:&str="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+nm4kAAAAASUVORK5CYII=";
    #[test]
    fn image_settings_are_explicit_private_and_do_not_return_credentials() {
        let data = Temp::new();
        assert!(!configured(&data.0, true));
        let public = save(
            &data.0,
            input("https://images.example/v1", Some("private-test-key")),
        )
        .unwrap();
        assert!(public.has_api_key);
        assert!(!serde_json::to_string(&public)
            .unwrap()
            .contains("private-test-key"));
        save(&data.0, input("https://images.example/v1", None)).unwrap();
        assert_eq!(load(&data.0).unwrap().api_key, "private-test-key");
        assert!(!configured(&data.0, false));
        save(&data.0, input("http://127.0.0.1:9000/v1", None)).unwrap();
        assert!(load(&data.0).unwrap().api_key.is_empty());
        assert!(configured(&data.0, false));
        for url in [
            "http://192.168.1.42/v1",
            "https://user:secret@example.com/v1",
            "https://example.com/v1?key=secret",
        ] {
            assert!(save(&data.0, input(url, Some("key"))).is_err());
        }
    }
    #[tokio::test]
    async fn actual_image_generation_saves_an_artifact_and_stale_consent_cannot_use_a_new_provider()
    {
        use axum::{routing::post, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(
            axum::serve(
                listener,
                Router::new().route(
                    "/v1/images/generations",
                    post(move |axum::Json(body): axum::Json<Value>| {
                        let count = count.clone();
                        async move {
                            count.fetch_add(1, Ordering::SeqCst);
                            assert_eq!(body["model"], "test-image");
                            assert_eq!(body["prompt"], "One tiny pixel");
                            axum::Json(json!({"data":[{"b64_json":PNG}]}))
                        }
                    }),
                ),
            )
            .into_future(),
        );
        let data = Temp::new();
        save(
            &data.0,
            input(&format!("http://{address}/v1"), Some("secret")),
        )
        .unwrap();
        let expected = revision(&data.0).unwrap();
        let manager = crate::agent::AgentManager::new(&data.0).unwrap();
        let session = manager.create(String::new(), "fixture".into()).unwrap().id;
        let (_tx, mut cancel) = watch::channel(false);
        let result = generate(
            &data.0,
            &session,
            "One tiny pixel",
            None,
            &expected,
            &mut cancel,
        )
        .await
        .unwrap();
        let artifact = read_artifact(&data.0, result["artifactId"].as_str().unwrap()).unwrap();
        assert_eq!(artifact.mime_type, "image/png");
        assert_eq!(artifact.data_base64, PNG);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        save(
            &data.0,
            input(&format!("http://{address}/v1"), Some("rotated")),
        )
        .unwrap();
        assert!(generate(
            &data.0,
            &session,
            "One tiny pixel",
            None,
            &expected,
            &mut cancel
        )
        .await
        .unwrap_err()
        .contains("changed"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        manager.delete(&session).unwrap();
        assert!(read_artifact(&data.0, result["artifactId"].as_str().unwrap()).is_err());
        server.abort();
    }
    #[test]
    fn artifact_reads_reject_traversal_unknown_formats_and_symbolic_links() {
        let data = Temp::new();
        for id in ["../secret", "../../settings.json", "not-a-uuid"] {
            assert!(read_artifact(&data.0, id).is_err());
        }
        assert!(format(b"<svg onload=alert(1)>").is_err());
        let directory = data.0.join("agent/artifacts");
        fs::create_dir_all(&directory).unwrap();
        let id = Uuid::new_v4().to_string();
        fs::write(
            directory.join(format!("{id}.json")),
            json!({"sessionId":Uuid::new_v4().to_string(),"extension":"png"}).to_string(),
        )
        .unwrap();
        fs::write(
            directory.join(format!("{id}.png")),
            b"<html>not an image</html>",
        )
        .unwrap();
        assert!(read_artifact(&data.0, &id).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(directory.join(format!("{id}.png"))).unwrap();
            let outside = data.0.join("outside.png");
            fs::write(&outside, STANDARD.decode(PNG).unwrap()).unwrap();
            std::os::unix::fs::symlink(outside, directory.join(format!("{id}.png"))).unwrap();
            assert!(read_artifact(&data.0, &id).is_err());
        }
    }
}
