//! Isolated execution of the bundled stable-diffusion.cpp image engine.
use base64::{engine::general_purpose::STANDARD, Engine};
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
const PREVIEW_FRAMES: u32 = 4;
const PREVIEW_SIDE: u32 = 96;
const MAX_PREVIEW_SIDE: u32 = 384;
const MAX_PREVIEW_FILE: u64 = 1024 * 1024;
const MAX_PREVIEW_BASE64: usize = 48 * 1024;
const PREVIEW_FILE: &str = "preview.png";
const RUN_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const LOCK: &str = include_str!("../../image.runtime.lock.json");
const MANIFEST_SHA256: &str = env!("H_STUDIO_IMAGE_MANIFEST_SHA256");

#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImageStage {
    LoadingModel,
    EncodingPrompt,
    Generating,
    Decoding,
}

impl ImageStage {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LoadingModel => "Loading model",
            Self::EncodingPrompt => "Encoding prompt",
            Self::Generating => "Generating",
            Self::Decoding => "Decoding image",
        }
    }
}

/// Loading counters describe one native tensor batch, not the whole image job.
/// Keeping them separate prevents a completed file transfer becoming sampled
/// image progress or implying that every model component is already resident.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) struct ImageStageProgress {
    pub stage: ImageStage,
    pub percent: Option<u32>,
    pub loading_part: Option<u32>,
}

impl ImageStageProgress {
    fn phase(stage: ImageStage) -> Self {
        Self {stage, percent: None, loading_part: None}
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum EngineFailure { Memory, DeviceLost }

fn failure_line(line: &[u8]) -> Option<EngineFailure> {
    let line = std::str::from_utf8(line).ok()?.trim().to_ascii_lowercase();
    if !["[e] ", "[w] ", "ggml_", "vulkan", "vk::", "vk_error_", "terminate called", "what():"]
        .iter().any(|prefix| line.starts_with(prefix)) {
        return None;
    }
    if line.contains("vk_error_device_lost") || line.contains("error_device_lost") || line.contains("errordevicelost") {
        Some(EngineFailure::DeviceLost)
    } else if line.contains("out of memory") || line.contains("cannot make enough memory available")
        || line.contains("failed to allocate") || line.contains("not enough device memory")
        || line.contains("out_of_device_memory") || line.contains("out_of_host_memory")
        || line.contains("erroroutofdevicememory") || line.contains("erroroutofhostmemory")
        || line.contains("cannot allocate memory") || line.contains("std::bad_alloc") {
        Some(EngineFailure::Memory)
    } else { None }
}

fn stage_line(line: &[u8]) -> Option<ImageStage> {
    let line = std::str::from_utf8(line).ok()?.trim().strip_prefix("[I] ")?;
    if line.starts_with("loading diffusion model from ") || line.starts_with("loading model from ") {
        Some(ImageStage::LoadingModel)
    } else if line.starts_with("generate_image ") {
        Some(ImageStage::EncodingPrompt)
    } else if line.starts_with("generating image: ") {
        Some(ImageStage::Generating)
    } else if line.starts_with("decoding ") && line.contains("latents") {
        Some(ImageStage::Decoding)
    } else { None }
}

fn loading_complete_line(line: &[u8]) -> bool {
    std::str::from_utf8(line).ok().is_some_and(|line| {
        line.trim().starts_with("[I] loading tensors completed,")
    })
}

fn loading_progress_line(line: &[u8]) -> Option<(u32, u32)> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let (_, transfer) = line.strip_prefix('|')?.split_once('|')?;
    let (fraction, speed) = transfer.trim().split_once(" - ")?;
    let speed = speed.trim().split_whitespace().next()?;
    let amount = speed.strip_suffix("MB/s").or_else(|| speed.strip_suffix("GB/s"))?;
    let amount: f64 = amount.parse().ok()?;
    if !amount.is_finite() || amount < 0.0 { return None; }
    let (completed, total) = fraction.split_once('/')?;
    let (completed, total) = (completed.trim().parse::<u32>().ok()?, total.trim().parse::<u32>().ok()?);
    (completed > 0 && total > 0 && completed <= total).then_some((completed, total))
}

#[derive(Default)]
struct LoadingProgress {
    /// Native stage to restore after loading a component on demand.
    phase: Option<ImageStage>,
    part: u32,
    current: Option<(u32, u32)>,
    reported: Option<ImageStageProgress>,
}

impl LoadingProgress {
    fn sampling(&mut self) -> Option<ImageStageProgress> {
        self.phase = Some(ImageStage::Generating);
        self.current = None;
        let next = ImageStageProgress::phase(ImageStage::Generating);
        if self.reported == Some(next) { return None; }
        self.reported = Some(next);
        Some(next)
    }
    fn line(&mut self, line: &[u8]) -> Option<ImageStageProgress> {
        let next = if let Some(phase) = stage_line(line) {
            self.phase = Some(phase);
            self.current = None;
            ImageStageProgress::phase(phase)
        } else if let Some((completed, total)) = loading_progress_line(line) {
            if self.current.is_none_or(|(previous, previous_total)| previous_total != total || completed < previous) {
                self.part = self.part.saturating_add(1);
            }
            self.current = Some((completed, total));
            ImageStageProgress {stage: ImageStage::LoadingModel,
                percent: Some((u64::from(completed) * 100 / u64::from(total)) as u32), loading_part: Some(self.part)}
        } else if loading_complete_line(line) && self.current.take().is_some() {
            ImageStageProgress::phase(self.phase.unwrap_or(ImageStage::LoadingModel))
        } else { return None; };
        if self.reported == Some(next) { return None; }
        self.reported = Some(next);
        Some(next)
    }
}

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

#[derive(Debug, Clone, Copy)]
pub(crate) struct VulkanPlacement {
    pub budget_mib: u64,
    pub text_encoder_cpu: bool,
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
    pub(crate) vulkan: Option<VulkanPlacement>,
    pub(crate) vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround,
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

#[cfg(target_os = "macos")]
fn runtime_manifest(resources: &Path) -> Result<(PathBuf, RuntimeManifest, Vec<u8>), String> {
    runtime_manifest_bound(resources, MANIFEST_SHA256)
}

pub(crate) fn regular_file(path: &Path, limit: u64) -> io::Result<File> {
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
    available_backends_bound(resources, MANIFEST_SHA256)
}

pub(crate) fn available_backends_bound(resources: &Path, manifest_hash: &str) -> Vec<ImageBackend> {
    let Ok((directory, manifest, _)) = runtime_manifest_bound(resources, manifest_hash) else {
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

/// A bundled executable can exist without a working Vulkan ICD. Require a
/// single Vulkan device so its ordinal matches the single VRAM pool sampled
/// by the caller. A missing INT8 diagnostic is treated as unsupported.
pub(crate) async fn probe_vulkan(resources: &Path) -> Option<bool> {
    let root = resources.to_owned();
    let binary = tokio::task::spawn_blocking(move || engine_binary(&root, ImageBackend::Vulkan))
        .await
        .ok()?
        .ok()?;
    let mut child = engine_command(&binary)
        .arg("--list-devices")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?.take(64 * 1024);
    let mut stderr = child.stderr.take()?.take(64 * 1024);
    let probe = async {
        let mut devices = Vec::new();
        let mut diagnostics = Vec::new();
        tokio::try_join!(
            stdout.read_to_end(&mut devices),
            stderr.read_to_end(&mut diagnostics),
        )
        .ok()?;
        child.wait().await.ok()?.success().then_some(())?;
        parse_vulkan_probe(&devices, &diagnostics)
    };
    tokio::time::timeout(Duration::from_secs(25), probe).await.ok()?
}

fn parse_vulkan_probe(devices: &[u8], diagnostics: &[u8]) -> Option<bool> {
    let devices = String::from_utf8_lossy(devices);
    let mut names = devices.lines().filter_map(|line| {
        let (name, _) = line.split_once('\t')?;
        let name = name.trim().to_ascii_lowercase();
        let ordinal = name.strip_prefix("vulkan")?;
        ordinal.parse::<usize>().ok()
    });
    if names.next() != Some(0) || names.next().is_some() {
        return None;
    }
    let has_int8_dot = String::from_utf8_lossy(diagnostics)
        .lines()
        .find_map(|line| {
            let diagnostic = line.strip_prefix("ggml_vulkan: 0 = ")?;
            let (_, features) = diagnostic.split_once(" | ")?;
            features.split(" | ").find_map(|feature| match feature.trim() {
                "int dot: 0" => Some(false),
                "int dot: 1" => Some(true),
                _ => None,
            })
        })
        .unwrap_or(false);
    Some(has_int8_dot)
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

pub(crate) fn validate_prompt(prompt: &str) -> Result<(), String> {
    if prompt.trim().is_empty() || prompt.len() > 4096 || prompt.contains('\0') {
        return Err("Enter an image prompt of up to 4,096 bytes.".into());
    }
    Ok(())
}

fn validate_request(request: &ImageRequest) -> Result<(), String> {
    validate_prompt(&request.prompt)?;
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

async fn read_preview(path: &Path) -> Option<String> {
    let file = tokio::fs::File::open(path).await.ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PREVIEW_FILE + 1)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    if bytes.len() as u64 > MAX_PREVIEW_FILE {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PREVIEW_SIDE);
    limits.max_image_height = Some(MAX_PREVIEW_SIDE);
    limits.max_alloc = Some(2 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if image.width() > PREVIEW_SIDE || image.height() > PREVIEW_SIDE {
        image = image.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE);
    }
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image.into_rgb8())
        .write_to(&mut png, ImageFormat::Png)
        .ok()?;
    let encoded = STANDARD.encode(png.into_inner());
    (encoded.len() <= MAX_PREVIEW_BASE64).then_some(encoded)
}

async fn monitor(
    mut stream: impl AsyncRead + Unpin,
    preview_path: Option<&Path>,
    preview_interval: u32,
    mut progress: impl FnMut(u32, u32, Option<String>),
    mut stage: impl FnMut(ImageStageProgress),
) -> io::Result<Option<EngineFailure>> {
    let mut chunk = [0; 4096];
    let mut line = Vec::new();
    let mut oversized = false;
    let mut sent_previews = 0;
    let mut last_preview = None;
    let mut failure = None;
    let mut loading = LoadingProgress::default();
    loop {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            if !oversized {
                failure = failure_line(&line).or(failure);
                if let Some(next) = loading.line(&line) { stage(next); }
            }
            return Ok(failure);
        }
        for &byte in &chunk[..count] {
            if matches!(byte, b'\r' | b'\n' | b'\x1b') {
                if !oversized {
                    failure = failure_line(&line).or(failure);
                    if let Some(next) = loading.line(&line) { stage(next); }
                    if let Some((step, total)) = progress_line(&line) {
                        if let Some(next) = loading.sampling() { stage(next); }
                        // Repeated and intermediate denoiser steps can replace the same
                        // frame. Read only complete images and bound traffic per run.
                        let preview = if let Some(path) = preview_path.filter(|_| sent_previews < PREVIEW_FRAMES
                            && (step.is_multiple_of(preview_interval) || step == total)
                        ) {
                            read_preview(path)
                                .await
                                .filter(|image| last_preview.as_ref() != Some(image))
                        } else {
                            None
                        };
                        if let Some(image) = &preview {
                            sent_previews += 1;
                            last_preview = Some(image.clone());
                        }
                        progress(step, total, preview);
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
    // GGML's legacy image backend checks presence, so Off must remove an
    // inherited switch instead of setting its value to zero.
    command.env_remove("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM");
    command.env_remove("HSTUDIO_VULKAN_MEMORY_WORKAROUND");
    command.env_remove("CUDA_SCALE_LAUNCH_QUEUES");
    if backend == ImageBackend::Vulkan && request.vulkan_memory_workaround == crate::settings::VulkanMemoryWorkaround::On {
        command.env("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM", "1");
    }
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
            "info",
            "--backend",
            if request.vulkan.is_some_and(|placement| placement.text_encoder_cpu) {
                "Vulkan0,te=cpu"
            } else {
                backend.device()
            },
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
        .args([
            "--preview",
            "proj",
            "--preview-interval",
            &request.steps.div_ceil(PREVIEW_FRAMES).to_string(),
            "--preview-path",
            PREVIEW_FILE,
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
        .stderr(Stdio::piped());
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
    if let Some(placement) = request.vulkan {
        // Round down to a whole MiB before converting to the engine's GiB.
        // An explicit budget keeps its native fitter inside our VRAM policy.
        let budget_gib = placement.budget_mib as f64 / 1024.0;
        command.args(["--auto-fit", "on", "--max-vram", &budget_gib.to_string()]);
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

pub(crate) async fn generate_with_stages(
    resources: &Path, model: &ImageModel, request: &ImageRequest, backend: ImageBackend,
    cancel: &mut watch::Receiver<bool>, progress: impl FnMut(u32, u32, Option<String>) + Send,
    stage: impl FnMut(ImageStageProgress) + Send,
) -> Result<Vec<u8>, String> {
    generate_bound_with_stages(
        resources,
        MANIFEST_SHA256,
        model,
        request,
        backend,
        cancel,
        progress,
        stage,
    )
    .await
}

#[cfg(test)]
pub(crate) async fn generate_bound(
    resources: &Path,
    manifest_hash: &str,
    model: &ImageModel,
    request: &ImageRequest,
    backend: ImageBackend,
    cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
) -> Result<Vec<u8>, String> {
    generate_bound_with_stages(resources, manifest_hash, model, request, backend, cancel, progress, |_| {}).await
}

pub(crate) async fn generate_bound_with_stages(
    resources: &Path, manifest_hash: &str, model: &ImageModel, request: &ImageRequest,
    backend: ImageBackend, cancel: &mut watch::Receiver<bool>,
    progress: impl FnMut(u32, u32, Option<String>) + Send,
    mut stage: impl FnMut(ImageStageProgress) + Send,
) -> Result<Vec<u8>, String> {
    validate_request(request)?;
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    stage(ImageStageProgress::phase(ImageStage::LoadingModel));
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
    let preview = scratch.0.join(PREVIEW_FILE);
    let mut child =
        generation_command(&binary, backend, model, request, input.as_deref(), &output)?
            .spawn()
            .map_err(|_| "The image engine could not start.")?;
    let stdout = child.stdout.take().expect("image engine stdout");
    let stderr = child.stderr.take().expect("image engine stderr");
    let (status, failure) = tokio::select! {
        biased;
        _ = async { let _ = cancel.wait_for(|cancelled| *cancelled).await; } => {
            let _ = child.kill().await;
            return Err("Cancelled".into());
        }
        result = tokio::time::timeout(RUN_TIMEOUT, async {
            let (status, output_failure, error_failure) = tokio::try_join!(
                child.wait(),
                monitor(stdout, Some(&preview), request.steps.div_ceil(PREVIEW_FRAMES), progress, stage),
                monitor(stderr, None, 1, |_, _, _| {}, |_| {}),
            )?;
            Ok::<_, io::Error>((status, error_failure.or(output_failure)))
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
        return Err(match failure {
            Some(EngineFailure::Memory) => "The image engine ran out of memory. Reduce the image size, unload other models, or review Memory protection in Settings.",
            Some(EngineFailure::DeviceLost) => "The GPU stopped responding during image generation. Restart the provider and try a smaller image or another device.",
            None => "The image engine could not generate the image. Check the model files and available memory.",
        }.into());
    }
    let expected_dimensions = (request.width, request.height);
    tokio::task::spawn_blocking(move || {
        let bytes = crate::agent_images::read_attachment_file(&output).map_err(|_| {
            "The image engine did not return a usable PNG within the attachment limit."
        })?;
        let (_, width, height) = image_dimensions(&bytes, true)
            .map_err(|_| "The image engine returned an invalid or oversized PNG.")?;
        if (width, height) != expected_dimensions {
            return Err("The image engine returned a different image size than requested. Check this model's supported sizes.".into());
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| "Could not read the generated image.")?
}

#[cfg(all(test, unix))]
pub(crate) use tests::fake_engine;
#[cfg(test)]
pub(crate) use tests::fake_model;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_pinned_vulkan_probe_without_assuming_a_vendor() {
        let devices = b"Vulkan0\tAdapter\nCPU\tHost\n";
        assert_eq!(parse_vulkan_probe(devices, b"ggml_vulkan: 0 = Adapter | int dot: 0 | next: 1"), Some(false));
        assert_eq!(parse_vulkan_probe(devices, b"ggml_vulkan: 0 = Adapter | int dot: 1"), Some(true));
        assert_eq!(parse_vulkan_probe(devices, b""), Some(false));
        assert_eq!(parse_vulkan_probe(b"Vulkan0\tAdapter\nVulkan1\tAdapter\n", b""), None);
    }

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
    fn loading_counters_are_distinct_from_sampling_and_accept_large_tensor_totals() {
        assert_eq!(loading_progress_line(b"|###### | 1700/3400 - 512.00MB/s"), Some((1700, 3400)));
        assert_eq!(loading_progress_line(b"|###### | 1700/3400 - 1.25GB/s - ETA 00:01"), Some((1700, 3400)));
        assert_eq!(progress_line(b"|###### | 1700/3400 - 512.00MB/s"), None);
        for line in [b"|### | 1/25 - 0.25s/it".as_slice(), b"|### | 1/25 - 4.00it/s", b"|### | 5/4 - 1.00MB/s",
            b"|### | 1/0 - 1.00GB/s", b"|### | 0/4 - 1.00MB/s", b"|### | 1/4 - NaNMB/s", b"prompt: |### | 1/4 - 1.00MB/s"] {
            assert_eq!(loading_progress_line(line), None);
        }
    }

    #[test]
    fn loading_parts_reset_counters_and_restore_the_real_native_phase() {
        let mut progress = LoadingProgress::default();
        assert_eq!(progress.line(b"[I] generate_image 512x384"), Some(ImageStageProgress::phase(ImageStage::EncodingPrompt)));
        assert_eq!(progress.line(b"|### | 600/1200 - 1.00GB/s"), Some(ImageStageProgress {
            stage:ImageStage::LoadingModel, percent:Some(50), loading_part:Some(1),
        }));
        assert_eq!(progress.line(b"|### | 600/1200 - 1.20GB/s"), None);
        assert_eq!(progress.line(b"|### | 1200/1200 - 1.00GB/s").unwrap().percent, Some(100));
        let completed = progress.line(b"[I] loading tensors completed, taking 1.00s").unwrap();
        assert_eq!(completed, ImageStageProgress::phase(ImageStage::EncodingPrompt));
        let next = progress.line(b"|### | 1/4 - 5.00MB/s").unwrap();
        assert_eq!((next.percent, next.loading_part), (Some(25), Some(2)));
        // A new sampling bar also clears a load counter if no completion line
        // was delivered (for example, an older runtime's log configuration).
        assert_eq!(progress.sampling(), Some(ImageStageProgress::phase(ImageStage::Generating)));
        assert_eq!(progress.sampling(), None);
        let next = progress.line(b"|### | 2/8 - 5.00MB/s").unwrap();
        assert_eq!(next.loading_part, Some(3));
        assert_eq!(progress.line(b"[I] loading tensors completed, taking 1.00s"), Some(ImageStageProgress::phase(ImageStage::Generating)));
        assert_eq!(progress.line(b"[I] decoding 1 latents"), Some(ImageStageProgress::phase(ImageStage::Decoding)));
    }

    #[tokio::test]
    async fn fragmented_loading_output_never_advances_sampled_image_progress() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(32);
        let task = tokio::spawn(async move {
            for bytes in [b"[I] generate_image 512x384\n\r|##".as_slice(), b"## | 600/1200 - 1.00GB/s\x1b[K\r",
                b"|#### | 1200/1200 - 1.00GB/s\x1b[K\n[I] loading tensors completed, taking 1s\n",
                b"[I] generating image: 1/1 - seed 42\n\r|====>| 1/25 - 2.0it/s\x1b[K\r"] {
                writer.write_all(bytes).await.unwrap();
            }
        });
        let mut sampled = Vec::new();
        let mut phases = Vec::new();
        assert_eq!(monitor(reader, None, 1, |step,total,_| sampled.push((step,total)), |phase| phases.push(phase)).await.unwrap(), None);
        task.await.unwrap();
        assert_eq!(sampled, vec![(1,25)]);
        assert!(phases.iter().any(|phase| phase.percent == Some(50) && phase.loading_part == Some(1)));
        assert!(phases.iter().any(|phase| phase.percent == Some(100) && phase.loading_part == Some(1)));
        assert_eq!(phases.last(), Some(&ImageStageProgress::phase(ImageStage::Generating)));
    }

    #[test]
    fn native_phase_and_failure_labels_never_expose_raw_log_data() {
        assert_eq!(stage_line(b"[I] loading diffusion model from '/private/model' --- diffusion_engine.cpp:692"), Some(ImageStage::LoadingModel));
        assert_eq!(stage_line(b"[I] generate_image 512x384 --- image.cpp:924"), Some(ImageStage::EncodingPrompt));
        assert_eq!(stage_line(b"[I] generating image: 1/1 - seed 42 --- image.cpp:976"), Some(ImageStage::Generating));
        assert_eq!(stage_line(b"[I] decoding 1 latents --- image.cpp:659"), Some(ImageStage::Decoding));
        assert_eq!(stage_line(b"[I] prompt: private text loading model"), None);
        assert_eq!(stage_line(b"private user text"), None);
        assert_eq!(failure_line(b"[W] model manager cannot make enough memory available on Vulkan0: /private/model"), Some(EngineFailure::Memory));
        assert_eq!(failure_line(b"vk::Device::waitForFences: ErrorDeviceLost VK_ERROR_DEVICE_LOST"), Some(EngineFailure::DeviceLost));
        assert_eq!(failure_line(b"vk::Device::allocateMemory: ErrorOutOfDeviceMemory"), Some(EngineFailure::Memory));
        assert_eq!(failure_line(b"what(): std::bad_alloc"), Some(EngineFailure::Memory));
        assert_eq!(failure_line(b"[I] memory usage 1024MB"), None);
        assert_eq!(failure_line(b"[I] prompt: a cube labelled out of memory, VK_ERROR_DEVICE_LOST"), None);
        assert_eq!(failure_line(b"user prompt says failed to allocate"), None);
        assert_eq!(serde_json::to_string(&ImageStage::EncodingPrompt).unwrap(), "\"encodingPrompt\"");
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

    #[tokio::test]
    async fn preview_reader_ignores_missing_incomplete_and_oversized_files() {
        let scratch = Scratch::create().unwrap();
        let path = scratch.0.join(PREVIEW_FILE);
        assert!(read_preview(&path).await.is_none());
        fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(read_preview(&path).await.is_none());
        image::RgbImage::new(MAX_PREVIEW_SIDE + 1, 1)
            .save(&path)
            .unwrap();
        assert!(read_preview(&path).await.is_none());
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
            vulkan: None,
            vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround::Auto,
        };
        assert!(validate_request(&request).is_ok());
        request.guidance = Some(f32::NAN);
        assert!(validate_request(&request).is_err());
        request.guidance = Some(1.0);
        request.height = 8192;
        assert!(validate_request(&request).is_err());
    }

    #[cfg(unix)]
    pub(crate) fn fake_engine(root: &Path, script: &str) -> (ImageModel, String) {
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
        image::RgbImage::new(128, 64)
            .save(binary.with_file_name("preview.png"))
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
        (fake_model(root), digest)
    }

    /// Metadata-only image weights shared by filesystem tests on every OS.
    /// Executable fixtures belong in fake_engine and remain Unix-specific.
    pub(crate) fn fake_model(root: &Path) -> ImageModel {
        fs::create_dir_all(root).unwrap();
        let weights = root.join("fixture.safetensors");
        fs::write(&weights, "fake weights").unwrap();
        ImageModel {
            weights,
            text_encoder: None,
            clip_l: None,
            clip_g: None,
            t5xxl: None,
            vae: None,
            complete_checkpoint: true,
            sigma_preset: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn image_vulkan_workaround_honors_explicit_overrides() {
        let scratch = Scratch::create().unwrap();
        let (model, _) = fake_engine(&scratch.0, "#!/bin/sh\nexit 0\n");
        let mut request = ImageRequest {
            prompt: "A texture".into(), width: 512, height: 512, steps: 2,
            seed: None, input_image: None, guidance: None, vulkan: None,
            vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround::Auto,
        };
        let flag = std::ffi::OsStr::new("GGML_VK_DISABLE_HOST_VISIBLE_VIDMEM");
        for mode in [crate::settings::VulkanMemoryWorkaround::Auto,
            crate::settings::VulkanMemoryWorkaround::On, crate::settings::VulkanMemoryWorkaround::Off] {
            request.vulkan_memory_workaround = mode;
            let command = generation_command(Path::new("/bin/echo"), ImageBackend::Vulkan,
                &model, &request, None, &scratch.0.join("result.png")).unwrap();
            let actual = command.as_std().get_envs().find(|(name, _)| *name == flag).unwrap().1;
            assert_eq!(actual, (mode == crate::settings::VulkanMemoryWorkaround::On).then_some(std::ffi::OsStr::new("1")));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rectangular_dimensions_reach_the_engine_and_mismatched_outputs_fail() {
        let scratch = Scratch::create().unwrap();
        let script = "#!/bin/sh\nset -eu\nwhile [ \"$#\" -gt 0 ]; do case \"$1\" in '--width') w=$2;; '--height') h=$2;; '--output') out=$2;; esac; shift; done\n[ \"$w\" = 512 ] && [ \"$h\" = 384 ]\ncp \"$(dirname \"$0\")/fixture.png\" \"$out\"\n";
        let (model, digest) = fake_engine(&scratch.0, script);
        let request = ImageRequest { prompt: "A red cube".into(), width: 512, height: 384, steps: 2,
            seed: Some(42), input_image: None, guidance: None, vulkan: None,
            vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround::Auto };
        let (_sender, mut cancel) = watch::channel(false);
        let failed = generate_bound(&scratch.0, &digest, &model, &request, ImageBackend::Cpu,
            &mut cancel, |_, _, _| {}).await.unwrap_err();
        assert!(failed.contains("different image size"), "{failed}");
        let binary = engine_directory(&scratch.0).join(ImageBackend::Cpu.file());
        image::RgbImage::new(512, 384).save(binary.with_file_name("fixture.png")).unwrap();
        let bytes = generate_bound(&scratch.0, &digest, &model, &request, ImageBackend::Cpu,
            &mut cancel, |_, _, _| {}).await.unwrap();
        assert_eq!(image_dimensions(&bytes, true), Ok((ImageFormat::Png, 512, 384)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn native_failures_are_read_from_both_streams_without_exposing_log_contents() {
        for (stream, error, expected) in [
            ("", "[W] model manager cannot make enough memory available on Vulkan0: /private/model", "ran out of memory"),
            (" >&2", "VK_ERROR_DEVICE_LOST secret-prompt", "GPU stopped responding"),
            (" >&2", "[E] failed to read /private/path secret-prompt", "could not generate"),
        ] {
            let scratch = Scratch::create().unwrap();
            let script = format!("#!/bin/sh\nprintf '%s\\n' '{error}'{stream}\nexit 1\n");
            let (model, digest) = fake_engine(&scratch.0, &script);
            let request = ImageRequest { prompt: "A red cube".into(), width: 512, height: 512, steps: 2,
                seed: None, input_image: None, guidance: None, vulkan: None,
                vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround::Auto };
            let (_sender, mut cancel) = watch::channel(false);
            let error = generate_bound(&scratch.0, &digest, &model, &request, ImageBackend::Cpu,
                &mut cancel, |_, _, _| {}).await.unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("secret-prompt"));
            assert!(!error.contains("/private"));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn renders_artifact_reports_progress_and_kills_cancelled_child() {
        let root = Scratch::create().unwrap();
        let script = concat!(
            "#!/bin/sh\nset -eu\n",
            "case $(cat prompt.txt) in 'cancel') exec /bin/sleep 30;; esac\n",
            "while [ \"$#\" -gt 0 ]; do case \"$1\" in '--preview-path') preview=$2;; '--output') out=$2; break;; esac; shift; done\n",
            "cp \"$(dirname \"$0\")/preview.png\" \"$preview\"\n",
            "printf '[I] loading diffusion model from private-file\\n[I] generate_image 512x512\\n[I] generating image: 1/1 - seed 42\\n'\n",
            "printf '\\r  |==>| 1/2 -   1.00s/it\\033[K\\r  |====| 2/2 -   1.00s/it\\033[K\\n'\n",
            "printf '[I] decoding 1 latents\\n'\n",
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
            vulkan: None,
            vulkan_memory_workaround: crate::settings::VulkanMemoryWorkaround::Auto,
        };
        let (cancel, mut receiver) = watch::channel(false);
        let mut progress = vec![];
        let mut stages = vec![];
        let image = generate_bound_with_stages(
            &root.0,
            &digest,
            &model,
            &request,
            ImageBackend::Cpu,
            &mut receiver,
            |step, total, preview| progress.push((step, total, preview)),
            |stage| stages.push(stage.stage),
        )
        .await
        .unwrap();
        assert_eq!(progress.len(), 2);
        assert!(stages.windows(2).any(|pair| pair == [ImageStage::EncodingPrompt, ImageStage::Generating]));
        assert_eq!(stages.last(), Some(&ImageStage::Decoding));
        let (step, total, preview) = &progress[0];
        assert_eq!((*step, *total), (1, 2));
        let preview = STANDARD.decode(preview.as_deref().unwrap()).unwrap();
        assert_eq!(image_dimensions(&preview, true), Ok((ImageFormat::Png, 96, 48)));
        assert_eq!(progress[1], (2, 2, None));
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
                    |_, _, _| {}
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
