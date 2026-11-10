//! Isolated execution of the bundled stable-diffusion.cpp image engine.
use image::{ImageFormat, ImageReader};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::watch,
};

const MAX_RUNTIME_FILE: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT_SIDE: u32 = 1536;
const MAX_INPUT_SIDE: u32 = 4096;
const MAX_INPUT_PIXELS: u32 = 8 * 1024 * 1024;
const RUN_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const LOCK: &str = include_str!("../../image.runtime.lock.json");
const MANIFEST_SHA256: &str = env!("H_STUDIO_IMAGE_MANIFEST_SHA256");

#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageBackend {
    Cpu,
    Vulkan,
    Metal,
}
impl ImageBackend {
    fn directory(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vulkan => "vulkan",
            Self::Metal => "metal",
        }
    }

    fn device(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Vulkan => "Vulkan0",
            Self::Metal => "MTL0",
        }
    }

    fn file(self) -> String {
        let suffix = std::env::consts::EXE_SUFFIX;
        let directory = if cfg!(target_os = "macos") {
            // Metal is a system framework; this binary also runs in CPU mode.
            "metal"
        } else {
            self.directory()
        };
        format!("{directory}/sd-cli{suffix}")
    }
}

#[derive(Debug, Clone)]
pub struct ImageModel {
    pub weights: PathBuf,
    pub text_encoder: Option<PathBuf>,
    pub clip_l: Option<PathBuf>,
    pub clip_g: Option<PathBuf>,
    pub t5xxl: Option<PathBuf>,
    pub vae: Option<PathBuf>,
    pub complete_checkpoint: bool,
    pub sigma_preset: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct ImageRequest {
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub seed: Option<i64>,
    pub input_image: Option<PathBuf>,
    pub guidance: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeManifest {
    schema: u32,
    platform: String,
    arch: String,
    commit: String,
    recipe_version: u32,
    files: BTreeMap<String, String>,
}

fn engine_directory(resources: &Path) -> PathBuf {
    resources.join("image-runtime")
}

fn runtime_manifest(resources: &Path) -> Result<(PathBuf, RuntimeManifest, Vec<u8>), String> {
    runtime_manifest_bound(resources, MANIFEST_SHA256)
}

fn regular_file(path: &Path, limit: u64) -> io::Result<File> {
    fn ordinary(metadata: fs::Metadata, limit: u64) -> io::Result<()> {
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > limit {
            return Err(io::Error::other("invalid image runtime file"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("image runtime file is a reparse point"));
            }
        }
        Ok(())
    }

    ordinary(path.symlink_metadata()?, limit)?;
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
    let file = options.open(path)?;
    ordinary(file.metadata()?, limit)?;
    Ok(file)
}

fn runtime_manifest_bound(
    resources: &Path,
    expected: &str,
) -> Result<(PathBuf, RuntimeManifest, Vec<u8>), String> {
    let directory = engine_directory(resources);
    let entry = directory.join("runtime-manifest.json");
    let bytes = regular_file(&entry, 8192)
        .and_then(|file| {
            let mut bytes = Vec::new();
            file.take(8193).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(|_| "The image engine is unavailable. Reinstall hStudio or prepare the image runtime for this source build.")?;
    if bytes.len() > 8192 || format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err("The image engine manifest does not match this hStudio build.".into());
    }
    let manifest: RuntimeManifest =
        serde_json::from_slice(&bytes).map_err(|_| "The image engine manifest is invalid.")?;
    let lock: serde_json::Value = serde_json::from_str(LOCK).expect("valid image runtime lock");
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    if manifest.schema != 1
        || manifest.commit != lock["commit"]
        || manifest.recipe_version != lock["recipeVersion"]
        || manifest.platform != platform
        || manifest.arch != arch
        || !manifest.files.contains_key("LICENSE")
        || !manifest.files.contains_key(&ImageBackend::Cpu.file())
        || manifest.files.keys().any(|name| {
            !matches!(name.as_str(), "LICENSE" | "THIRD-PARTY-NOTICES.txt")
                && !platform_backends()
                    .iter()
                    .any(|backend| backend.file() == *name)
        })
    {
        return Err("The image engine does not match this hStudio build.".into());
    }
    Ok((directory, manifest, bytes))
}

fn platform_backends() -> [ImageBackend; 2] {
    [
        ImageBackend::Cpu,
        if cfg!(target_os = "macos") {
            ImageBackend::Metal
        } else {
            ImageBackend::Vulkan
        },
    ]
}

pub fn available_backends(resources: &Path) -> Vec<ImageBackend> {
    let Ok((directory, manifest, _)) = runtime_manifest(resources) else {
        return vec![];
    };
    platform_backends()
        .into_iter()
        .filter(|backend| {
            let file = backend.file();
            manifest.files.contains_key(&file)
                && fs::symlink_metadata(directory.join(file)).is_ok_and(|meta| meta.is_file())
        })
        .collect()
}

fn verified_file(directory: &Path, name: &str, expected: &str) -> Result<PathBuf, String> {
    let path = directory.join(name);
    let check = || -> io::Result<String> {
        let root = directory.canonicalize()?;
        let canonical = path.canonicalize()?;
        if !canonical.starts_with(&root) {
            return Err(io::Error::other(
                "image runtime path escapes the resource directory",
            ));
        }
        let mut hash = Sha256::new();
        let size = io::copy(
            &mut regular_file(&path, MAX_RUNTIME_FILE)?.take(MAX_RUNTIME_FILE + 1),
            &mut hash,
        )?;
        if size > MAX_RUNTIME_FILE {
            return Err(io::Error::other(
                "image runtime file exceeds its size limit",
            ));
        }
        Ok(format!("{:x}", hash.finalize()))
    };
    if !check().is_ok_and(|digest| digest == expected) {
        return Err("Image engine integrity verification failed. Reinstall hStudio.".into());
    }
    Ok(path)
}

/// Returns verified hashes indexed by path relative to the resource root.
#[cfg(target_os = "macos")]
pub(crate) fn service_assets(resources: &Path) -> Result<BTreeMap<String, String>, String> {
    let manifest_path = engine_directory(resources).join("runtime-manifest.json");
    match manifest_path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() <= 8192 => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        _ => return Err("The image engine manifest is invalid.".into()),
    }
    let (directory, manifest, manifest_bytes) = runtime_manifest(resources)?;
    let mut files = BTreeMap::new();
    files.insert(
        "image-runtime/runtime-manifest.json".into(),
        format!("{:x}", Sha256::digest(&manifest_bytes)),
    );
    for (name, hash) in &manifest.files {
        verified_file(&directory, name, hash)?;
        files.insert(format!("image-runtime/{name}"), hash.clone());
    }
    Ok(files)
}

fn engine_binary(resources: &Path, backend: ImageBackend) -> Result<PathBuf, String> {
    engine_binary_bound(resources, backend, MANIFEST_SHA256)
}

fn engine_binary_bound(
    resources: &Path,
    backend: ImageBackend,
    expected: &str,
) -> Result<PathBuf, String> {
    let (directory, manifest, _) = runtime_manifest_bound(resources, expected)?;
    let name = backend.file();
    let expected = manifest
        .files
        .get(&name)
        .ok_or("The requested image backend is not available in this hStudio build.")?;
    verified_file(&directory, &name, expected)
}

fn engine_command(binary: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .env_remove("GGML_BACKEND_PATH")
        .env_remove("DYLD_LIBRARY_PATH")
        .env_remove("DYLD_INSERT_LIBRARIES")
        .env_remove("LD_PRELOAD")
        .env_remove("LD_LIBRARY_PATH");
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
}

/// A bundled Vulkan executable can exist even if the system has no usable ICD.
/// Refuse ambiguous device numbering rather than guessing which GPU was measured.
pub async fn supports_device(resources: &Path, backend: ImageBackend) -> bool {
    let root = resources.to_owned();
    let Ok(Ok(binary)) = tokio::task::spawn_blocking(move || engine_binary(&root, backend)).await
    else {
        return false;
    };
    let mut command = engine_command(&binary);
    command
        .arg("--list-devices")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let stdout = child.stdout.take().expect("image device probe stdout");
    let probe = async {
        let mut output = Vec::new();
        stdout.take(64 * 1024).read_to_end(&mut output).await.ok()?;
        let status = child.wait().await.ok()?;
        status.success().then_some(output)
    };
    let Ok(Some(output)) = tokio::time::timeout(Duration::from_secs(25), probe).await else {
        return false;
    };
    let prefix = if backend == ImageBackend::Metal {
        "mtl"
    } else {
        backend.directory()
    };
    let names: Vec<_> = String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            line.split_once('\t')
                .map(|(name, _)| name.trim().to_ascii_lowercase())
        })
        .filter(|name| {
            name == prefix
                || name.strip_prefix(prefix).is_some_and(|rest| {
                    !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .collect();
    names.len() == 1 && names[0].eq_ignore_ascii_case(backend.device())
}

struct Scratch(PathBuf);
impl Scratch {
    fn create() -> io::Result<Self> {
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("h-studio-image-{}", uuid::Uuid::new_v4()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate_request(request: &ImageRequest) -> Result<(), String> {
    if request.prompt.trim().is_empty()
        || request.prompt.len() > 4096
        || request.prompt.contains('\0')
    {
        return Err("Enter an image prompt of up to 4,096 bytes.".into());
    }
    if [request.width, request.height]
        .iter()
        .any(|side| !(256..=MAX_OUTPUT_SIDE).contains(side) || side % 64 != 0)
        || !(1..=100).contains(&request.steps)
    {
        return Err(
            "Use image dimensions between 256 and 1,536 in multiples of 64 and 1 to 100 steps."
                .into(),
        );
    }
    if request
        .guidance
        .is_some_and(|value| !value.is_finite() || !(0.0..=30.0).contains(&value))
        || request.seed.is_some_and(|seed| seed < 0)
    {
        return Err("The image guidance or seed is invalid.".into());
    }
    Ok(())
}

fn file_path(path: &Path) -> Result<PathBuf, String> {
    let full = path
        .canonicalize()
        .map_err(|_| "An image model component is missing.")?;
    let valid_extension = full
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["gguf", "safetensors", "sft"]
                .iter()
                .any(|valid| extension.eq_ignore_ascii_case(valid))
        });
    if !valid_extension
        || !full
            .metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
    {
        return Err("Image model components must be regular GGUF or Safetensors files.".into());
    }
    Ok(full)
}

fn image_dimensions(bytes: &[u8], require_png: bool) -> Result<(ImageFormat, u32, u32), String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "Could not inspect the image format.")?;
    let format = reader.format().ok_or("Use a PNG or JPEG image.")?;
    if format != ImageFormat::Png && (format != ImageFormat::Jpeg || require_png) {
        return Err("Use a PNG or JPEG image.".into());
    }
    reader.limits(decode_limits());
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| "The image header is invalid.")?;
    let max_side = if require_png {
        MAX_OUTPUT_SIDE
    } else {
        MAX_INPUT_SIDE
    };
    if width == 0
        || height == 0
        || width > max_side
        || height > max_side
        || width
            .checked_mul(height)
            .is_none_or(|pixels| pixels > MAX_INPUT_PIXELS)
    {
        return Err("The image dimensions exceed the supported limit.".into());
    }
    Ok((format, width, height))
}

fn decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_INPUT_SIDE);
    limits.max_image_height = Some(MAX_INPUT_SIDE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits
}

fn prepare_input(path: &Path, scratch: &Path) -> Result<PathBuf, String> {
    let bytes = crate::agent_images::read_attachment_file(path)?;
    let (format, _, _) = image_dimensions(&bytes, false)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decode_limits());
    let image = reader
        .decode()
        .map_err(|_| "The input image could not be decoded.")?;
    let input = scratch.join("input.png");
    image
        .to_rgb8()
        .save_with_format(&input, ImageFormat::Png)
        .map_err(|_| "Could not prepare the input image.")?;
    Ok(input)
}

fn progress_line(line: &[u8]) -> Option<(u32, u32)> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let (_, sample) = line.strip_prefix('|')?.split_once('|')?;
    let (fraction, speed) = sample.trim().split_once(" - ")?;
    if !speed.contains("s/it") && !speed.contains("it/s") {
        return None; // Tensor transfer also prints bars, with a byte-rate unit.
    }
    let (step, total) = fraction.split_once('/')?;
    let (step, total) = (step.trim().parse().ok()?, total.trim().parse().ok()?);
    (0 < step && step <= total && total <= 100).then_some((step, total))
}

async fn monitor(
    mut stream: impl AsyncRead + Unpin,
    mut progress: impl FnMut(u32, u32),
) -> io::Result<()> {
    let mut chunk = [0; 4096];
    let mut line = Vec::new();
    let mut oversized = false;
    loop {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Ok(());
        }
        for &byte in &chunk[..count] {
            if matches!(byte, b'\r' | b'\n' | b'\x1b') {
                if !oversized {
                    if let Some((step, total)) = progress_line(&line) {
                        progress(step, total);
                    }
                }
                line.clear();
                oversized = false;
            } else if line.len() < 512 && !oversized {
                line.push(byte);
            } else {
                oversized = true;
            }
        }
    }
}

fn generation_command(
    binary: &Path,
    backend: ImageBackend,
    model: &ImageModel,
    request: &ImageRequest,
    input: Option<&Path>,
    output: &Path,
) -> Result<Command, String> {
    let mut command = engine_command(binary);
    command
        .current_dir(
            output
                .parent()
                .ok_or("The image output folder is unavailable.")?,
        )
        .args([
            "--mode",
            "img_gen",
            "--log-level",
            "warn",
            "--backend",
            backend.device(),
        ])
        .args([
            "--batch-count",
            "1",
            "--lora-model-dir",
            "",
            "--embd-dir",
            "",
            "--disable-image-metadata",
            "--prompt-file",
            "prompt.txt",
        ])
        .args([
            "--width",
            &request.width.to_string(),
            "--height",
            &request.height.to_string(),
        ])
        .args([
            "--steps",
            &request.steps.to_string(),
            "--seed",
            &request.seed.unwrap_or(-1).to_string(),
        ])
        .arg("--output")
        .arg(output)
        .arg(if model.complete_checkpoint {
            "--model"
        } else {
            "--diffusion-model"
        })
        .arg(file_path(&model.weights)?)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (flag, path) in [
        ("--llm", &model.text_encoder),
        ("--clip_l", &model.clip_l),
        ("--clip_g", &model.clip_g),
        ("--t5xxl", &model.t5xxl),
        ("--vae", &model.vae),
    ] {
        if let Some(path) = path {
            command.arg(flag).arg(file_path(path)?);
        }
    }
    if let Some(guidance) = request.guidance {
        command.arg("--cfg-scale").arg(guidance.to_string());
    }
    if let Some(preset) = model.sigma_preset {
        command.arg("--sigmas").arg(preset);
    }
    if let Some(input) = input {
        command.arg("--init-img").arg(input);
    }
    Ok(command)
}

pub async fn generate(
    resources: &Path,
    model: &ImageModel,
    request: &ImageRequest,
    backend: ImageBackend,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32) + Send,
) -> Result<Vec<u8>, String> {
    generate_bound(
        resources,
        MANIFEST_SHA256,
        model,
        request,
        backend,
        cancel,
        progress,
    )
    .await
}

async fn generate_bound(
    resources: &Path,
    manifest_hash: &str,
    model: &ImageModel,
    request: &ImageRequest,
    backend: ImageBackend,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32) + Send,
) -> Result<Vec<u8>, String> {
    validate_request(request)?;
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let scratch = Scratch::create().map_err(|_| "Could not create a temporary image folder.")?;
    let resources = resources.to_owned();
    let directory = scratch.0.clone();
    let input = request.input_image.clone();
    let manifest_hash = manifest_hash.to_owned();
    let prepare = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let binary = engine_binary_bound(&resources, backend, &manifest_hash)?;
        let input = input
            .as_deref()
            .map(|path| prepare_input(path, &directory))
            .transpose()?;
        Ok((binary, input))
    });
    // Wait for the short local decode to finish before removing its directory.
    let (binary, input) = prepare
        .await
        .map_err(|_| "Could not prepare image generation.")??;
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    tokio::fs::write(scratch.0.join("prompt.txt"), request.prompt.as_bytes())
        .await
        .map_err(|_| "Could not prepare the image prompt.")?;
    let output = scratch.0.join("generated.png");
    let mut child =
        generation_command(&binary, backend, model, request, input.as_deref(), &output)?
            .spawn()
            .map_err(|_| "The image engine could not start.")?;
    let stdout = child.stdout.take().expect("image engine stdout");
    let status = tokio::select! {
        biased;
        _ = async { let _ = cancel.wait_for(|cancelled| *cancelled).await; } => {
            let _ = child.kill().await;
            return Err("Cancelled".into());
        }
        result = tokio::time::timeout(RUN_TIMEOUT, async {
            let (status, ()) = tokio::try_join!(child.wait(), monitor(stdout, progress))?;
            Ok::<_, io::Error>(status)
        }) => match result {
            Ok(Ok(status)) => status,
            Ok(Err(_)) => {
                let _ = child.kill().await;
                return Err("Communication with the image engine failed.".into());
            }
            Err(_) => {
                let _ = child.kill().await;
                return Err("Image generation exceeded its 30-minute limit.".into());
            }
        }
    };
    if !status.success() {
        return Err("The image engine could not generate the image. Check the model files and available memory.".into());
    }
    tokio::task::spawn_blocking(move || {
        let bytes = crate::agent_images::read_attachment_file(&output).map_err(|_| {
            "The image engine did not return a usable PNG within the attachment limit."
        })?;
        image_dimensions(&bytes, true)
            .map_err(|_| "The image engine returned an invalid or oversized PNG.")?;
        Ok(bytes)
    })
    .await
    .map_err(|_| "Could not read the generated image.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sampling_bars_report_generation_progress() {
        assert_eq!(
            progress_line(b"  |====>  |  5/20 -     0.50s/it - ETA 00:08"),
            Some((5, 20))
        );
        assert_eq!(
            progress_line(b"  |=====  | 20/20 -      2.00it/s"),
            Some((20, 20))
        );
        assert_eq!(progress_line(b"  |====>  |  5/20 -  12.30MB/s"), None);
        assert_eq!(progress_line(b"  |====>  | 21/20 -      2.00it/s"), None);
    }

    #[test]
    fn validates_dimensions_without_full_decode() {
        let scratch = Scratch::create().unwrap();
        let path = scratch.0.join("fixture.png");
        image::RgbImage::new(512, 512).save(&path).unwrap();
        let bytes = fs::read(path).unwrap();
        assert_eq!(
            image_dimensions(&bytes, true),
            Ok((ImageFormat::Png, 512, 512))
        );
        assert!(image_dimensions(b"not an image", false).is_err());
        let wide = scratch.0.join("wide.png");
        image::RgbImage::new(MAX_INPUT_SIDE + 1, 1)
            .save(&wide)
            .unwrap();
        assert!(image_dimensions(&fs::read(wide).unwrap(), false).is_err());
    }

    #[test]
    fn rejects_non_finite_options_and_unsupported_resolutions() {
        let mut request = ImageRequest {
            prompt: "An abstract texture".into(),
            width: 512,
            height: 512,
            steps: 4,
            seed: None,
            input_image: None,
            guidance: Some(1.0),
        };
        assert!(validate_request(&request).is_ok());
        request.guidance = Some(f32::NAN);
        assert!(validate_request(&request).is_err());
        request.guidance = Some(1.0);
        request.height = 8192;
        assert!(validate_request(&request).is_err());
    }

    #[cfg(unix)]
    fn fake_engine(root: &Path, script: &str) -> (ImageModel, String) {
        use std::os::unix::fs::PermissionsExt;

        let engine = engine_directory(root);
        let backend = ImageBackend::Cpu.file();
        let binary = engine.join(&backend);
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::write(&binary, script).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(engine.join("LICENSE"), "fixture").unwrap();
        image::RgbImage::new(512, 512)
            .save(binary.with_file_name("fixture.png"))
            .unwrap();
        let lock: serde_json::Value = serde_json::from_str(LOCK).unwrap();
        let manifest = serde_json::json!({
            "schema": 1, "platform": if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS },
            "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
            "commit": lock["commit"], "recipeVersion": lock["recipeVersion"],
            "files": BTreeMap::from([
                (backend, format!("{:x}", Sha256::digest(script.as_bytes()))),
                ("LICENSE".to_owned(), format!("{:x}", Sha256::digest(b"fixture"))),
            ]),
        });
        let bytes = manifest.to_string();
        let digest = format!("{:x}", Sha256::digest(bytes.as_bytes()));
        fs::write(engine.join("runtime-manifest.json"), bytes).unwrap();
        let weights = root.join("fixture.safetensors");
        fs::write(&weights, "fake weights").unwrap();
        (
            ImageModel {
                weights,
                text_encoder: None,
                clip_l: None,
                clip_g: None,
                t5xxl: None,
                vae: None,
                complete_checkpoint: true,
                sigma_preset: None,
            },
            digest,
        )
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn renders_artifact_reports_progress_and_kills_cancelled_child() {
        let root = Scratch::create().unwrap();
        let script = concat!(
            "#!/bin/sh\nset -eu\n",
            "case $(cat prompt.txt) in 'cancel') exec /bin/sleep 30;; esac\n",
            "while [ \"$#\" -gt 0 ]; do if [ \"$1\" = '--output' ]; then out=$2; break; fi; shift; done\n",
            "printf '\\r  |==>| 1/2 -   1.00s/it\\033[K\\r  |====| 2/2 -   1.00s/it\\033[K\\n'\n",
            "cp \"$(dirname \"$0\")/fixture.png\" \"$out\"\n"
        );
        let (model, digest) = fake_engine(&root.0, script);
        assert!(engine_binary_bound(&root.0, ImageBackend::Cpu, "other digest").is_err());
        let mut request = ImageRequest {
            prompt: "A texture".into(),
            width: 512,
            height: 512,
            steps: 2,
            seed: None,
            input_image: None,
            guidance: Some(1.0),
        };
        let (cancel, mut receiver) = watch::channel(false);
        let mut progress = vec![];
        let image = generate_bound(
            &root.0,
            &digest,
            &model,
            &request,
            ImageBackend::Cpu,
            &mut receiver,
            |step, total| progress.push((step, total)),
        )
        .await
        .unwrap();
        assert_eq!(progress, vec![(1, 2), (2, 2)]);
        assert_eq!(
            image_dimensions(&image, true),
            Ok((ImageFormat::Png, 512, 512))
        );

        request.prompt = "cancel".into();
        let delayed_cancel = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            cancel.send(true).unwrap();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                generate_bound(
                    &root.0,
                    &digest,
                    &model,
                    &request,
                    ImageBackend::Cpu,
                    &mut receiver,
                    |_, _| {}
                ),
                delayed_cancel
            )
        })
        .await
        .expect("cancellation did not terminate the engine");
        assert_eq!(result.unwrap_err(), "Cancelled");
        fs::write(
            engine_directory(&root.0).join(ImageBackend::Cpu.file()),
            "changed",
        )
        .unwrap();
        assert!(engine_binary_bound(&root.0, ImageBackend::Cpu, &digest).is_err());
    }
}
