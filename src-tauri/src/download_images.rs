//! Resolve image bundles from immutable marketplace repository files. The
//! installed manifest belongs to the verified publication, independent of the
//! download queue or changes to the upstream repository.
use super::*;
use std::collections::{BTreeMap, HashSet};

pub const SOURCE_ID: &str = "hstudio-images";
pub const ROOT_DIR: &str = ".hstudio-images";
const MAX_WEIGHT_FILES: usize = 128;
const MAX_PACKAGE_CHOICES: usize = 64;
const SAFETENSORS_HEADER_LIMIT: u64 = 4 * 1024 * 1024;
const IMAGE_INSPECTION_TIMEOUT: Duration = Duration::from_secs(25);
const UNKNOWN_LAYOUT: &str =
    "This file's tensor layout does not match an image pipeline supported by hStudio.";
const INDEXED_SHARD: &str =
    "This Safetensors file is part of an indexed shard set. Select an unsharded version.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ComponentKind {
    Model,
    Vae,
    ClipL,
    ClipG,
    T5xxl,
    TextEncoder,
}

impl ComponentKind {
    fn label(self) -> &'static str {
        match self {
            Self::Model => "diffusion weights",
            Self::Vae => "VAE",
            Self::ClipL => "CLIP-L encoder",
            Self::ClipG => "CLIP-G encoder",
            Self::T5xxl => "T5-XXL encoder",
            Self::TextEncoder => "text encoder",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Family {
    Sd1,
    Sd2,
    Sdxl,
    SdxlTurbo,
    Flux1,
    Flux1Schnell,
    ZImage,
    ZImageTurbo,
    Sd3,
    Chroma,
    Flux2,
    Flux2Klein4,
    Flux2Klein9,
    QwenImage,
    QwenImage21,
    QwenImage21Turbo,
    Anima,
}

impl Family {
    fn name(self) -> &'static str {
        match self {
            Self::Sd1 => "Stable Diffusion 1",
            Self::Sd2 => "Stable Diffusion 2",
            Self::Sdxl | Self::SdxlTurbo => "Stable Diffusion XL",
            Self::Flux1 | Self::Flux1Schnell => "FLUX.1",
            Self::ZImage | Self::ZImageTurbo => "Z-Image",
            Self::Sd3 => "Stable Diffusion 3",
            Self::Chroma => "Chroma",
            Self::Flux2 => "FLUX.2",
            Self::Flux2Klein4 | Self::Flux2Klein9 => "FLUX.2 klein",
            Self::QwenImage => "Qwen Image",
            Self::QwenImage21 | Self::QwenImage21Turbo => "Qwen Image 2.1",
            Self::Anima => "Anima",
        }
    }

    fn roles(self) -> &'static [ComponentKind] {
        use ComponentKind::*;
        match self {
            Self::Sd1 => &[Vae, ClipL],
            Self::Sd2 => &[], // Only the original combined SD 2 checkpoint is supported.
            Self::Sdxl | Self::SdxlTurbo => &[Vae, ClipL, ClipG],
            Self::Flux1 | Self::Flux1Schnell => &[Vae, ClipL, T5xxl],
            Self::Sd3 => &[Vae, ClipL, ClipG, T5xxl],
            Self::Chroma => &[Vae, T5xxl],
            Self::ZImage
            | Self::ZImageTurbo
            | Self::Flux2
            | Self::Flux2Klein4
            | Self::Flux2Klein9
            | Self::QwenImage
            | Self::QwenImage21
            | Self::QwenImage21Turbo
            | Self::Anima => &[Vae, TextEncoder],
        }
    }

    fn accepts_vae(self, channels: u64) -> bool {
        match self {
            Self::Sd1 | Self::Sd2 | Self::Sdxl | Self::SdxlTurbo => channels == 4,
            Self::Flux1
            | Self::Flux1Schnell
            | Self::ZImage
            | Self::ZImageTurbo
            | Self::Sd3
            | Self::Chroma => channels == 16,
            Self::Flux2 | Self::Flux2Klein4 | Self::Flux2Klein9 => channels == 32,
            Self::QwenImage | Self::QwenImage21 | Self::QwenImage21Turbo | Self::Anima => false,
        }
    }

    fn supports_edit(self) -> bool {
        matches!(self, Self::Sd1 | Self::Sd2 | Self::Sdxl)
    }

    fn text_encoder(self) -> Option<TextEncoder> {
        match self {
            Self::ZImage | Self::ZImageTurbo | Self::Flux2Klein4 => Some(TextEncoder::Qwen3_4B),
            Self::Flux2Klein9 => Some(TextEncoder::Qwen3_8B),
            Self::Flux2 => Some(TextEncoder::MistralSmall),
            Self::QwenImage => Some(TextEncoder::Qwen25Vl7B),
            Self::QwenImage21 | Self::QwenImage21Turbo => Some(TextEncoder::Qwen3Vl8B),
            Self::Anima => Some(TextEncoder::Qwen3_06B),
            _ => None,
        }
    }

    fn sigma_preset(self) -> Option<&'static str> {
        (self == Self::QwenImage21Turbo).then_some("qwen-image-2.1-turbo")
    }

    fn defaults(self, file: &str) -> (u32, u32, f32) {
        match self {
            Self::Sd1 | Self::Sd2 => (512, 20, 7.0),
            Self::Sdxl => (1024, 25, 5.0),
            Self::SdxlTurbo => (512, 4, 1.0),
            Self::Flux1 => (1024, 20, 1.0),
            Self::Flux1Schnell => (1024, 4, 1.0),
            Self::ZImage => (1024, 25, 5.0),
            Self::ZImageTurbo => (1024, 8, 1.0),
            Self::Sd3 => (1024, 28, 4.5),
            Self::Chroma => (1024, 25, 4.0),
            Self::Anima => {
                if filename_tag(file, "turbo") {
                    (1024, 10, 1.0)
                } else {
                    (1024, 32, 4.0)
                }
            }
            Self::Flux2 => (1024, 20, 1.0),
            Self::Flux2Klein4 | Self::Flux2Klein9 => {
                if filename_tag(file, "base") {
                    (1024, 20, 4.0)
                } else {
                    (1024, 4, 1.0)
                }
            }
            Self::QwenImage => (1024, 25, 2.5),
            Self::QwenImage21 => (1024, 25, 6.0),
            Self::QwenImage21Turbo => (1024, 8, 1.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Recipe {
    repo: String,
    revision: String,
    family: Family,
    license: String,
    complete_checkpoint: bool,
    components: Vec<Component>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Component {
    kind: ComponentKind,
    part: groups::Part,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageCatalogEntry {
    id: String,
    name: String,
    family: &'static str,
    description: &'static str,
    repo: String,
    file: String,
    license: String,
    size_bytes: u64,
    supports_edit: bool,
    repair_needed: bool,
    width: u32,
    height: u32,
    components: Vec<ImageCatalogComponent>,
}

impl ImageCatalogEntry {
    pub(crate) fn configuration_source(&self) -> Option<(&str, &str)> {
        (!self.repair_needed).then_some((self.id.as_str(), self.name.as_str()))
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImageCatalogComponent {
    name: String,
    file: String,
    kind: ComponentKind,
    size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    tensor_data_bytes: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDownloadOption {
    id: String,
    name: String,
    repo: String,
    file: String,
    revision: String,
    size_bytes: u64,
    supports_edit: bool,
    components: Vec<ImageCatalogComponent>,
    family: Option<&'static str>,
    width: Option<u32>,
    height: Option<u32>,
    complete_checkpoint: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    packages: Vec<ImageDownloadPackage>,
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImageDownloadPackage {
    id: String,
    size_bytes: u64,
    components: Vec<ImageCatalogComponent>,
}

pub struct InstalledImageModel {
    pub id: String,
    pub name: String,
    pub weights: PathBuf,
    pub vae: Option<PathBuf>,
    pub clip_l: Option<PathBuf>,
    pub clip_g: Option<PathBuf>,
    pub t5xxl: Option<PathBuf>,
    pub text_encoder: Option<PathBuf>,
    pub complete_checkpoint: bool,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub guidance: f32,
    pub sigma_preset: Option<&'static str>,
    pub supports_edit: bool,
    pub size_bytes: u64,
}

fn base_name(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

fn filename_tag(file: &str, tag: &str) -> bool {
    file.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case(tag))
}

fn is_indexed_safetensors_shard(file: &str) -> bool {
    let stem = base_name(file).to_ascii_lowercase();
    let Some(stem) = stem
        .strip_suffix(".safetensors")
        .or_else(|| stem.strip_suffix(".sft"))
    else {
        return false;
    };
    let Some((prefix, total)) = stem.rsplit_once("-of-") else {
        return false;
    };
    let Some((_, index)) = prefix.rsplit_once('-') else {
        return false;
    };
    index.len() == 5
        && total.len() == 5
        && index.bytes().all(|byte| byte.is_ascii_digit())
        && total.parse::<u32>().is_ok_and(|total| total > 1)
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn validate_file(file: &str) -> Result<(), String> {
    validate_portable_file(file, &[".safetensors", ".sft", ".gguf"])
        .map_err(|_| "Select a portable image weight file from the repository".into())
}

impl Recipe {
    fn validate(&self) -> Result<(), String> {
        validate_repo(&self.repo)?;
        let required = if self.complete_checkpoint {
            &[][..]
        } else {
            self.family.roles()
        };
        if !hex(&self.revision, 40)
            || self.license.len() > 256
            || self.components.len() != required.len() + 1
            || self.components[0].kind != ComponentKind::Model
            || self.components[1..]
                .iter()
                .map(|part| part.kind)
                .ne(required.iter().copied())
            || self
                .components
                .iter()
                .try_fold(0u64, |total, component| {
                    total.checked_add(component.part.size_bytes)
                })
                .is_none()
        {
            return Err("The saved image package has an invalid manifest.".into());
        }
        let mut names = HashSet::new();
        let mut files = HashSet::new();
        // Source receipts and partial paths share a stem with a member.
        for (index, component) in self.components.iter().enumerate() {
            let part = &component.part;
            validate_file(&part.file)?;
            let local = self.filename(index)?;
            let stem = local
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or_default();
            if !hex(&part.sha256, 64)
                || part.size_bytes == 0
                || !files.insert(&part.file)
                || !names.insert(stem.to_lowercase())
            {
                return Err(
                    "The image package has an unverified component or a filename collision.".into(),
                );
            }
        }
        Ok(())
    }

    pub(super) fn filename(&self, index: usize) -> Result<String, String> {
        let component = self
            .components
            .get(index)
            .ok_or("Unknown image component.")?;
        let name = base_name(&component.part.file);
        if index == 0 {
            return Ok(name.to_owned());
        }
        // Diffusers repos commonly use the same basename for multiple
        // encoders. Use separate names locally while preserving source paths.
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension)
            .ok_or("Invalid image component name.")?;
        Ok(format!("hstudio-aux-{index}.{extension}"))
    }

    fn id(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"hstudio-image-v2\0");
        digest.update(
            serde_json::to_vec(self).expect("image manifest consists of serializable fields"),
        );
        format!("{:x}", digest.finalize())
    }

    fn name(&self) -> String {
        name(&self.components[0].part.file)
    }

    fn entry(&self) -> ImageCatalogEntry {
        let (size, _, _) = self.family.defaults(&self.components[0].part.file);
        ImageCatalogEntry {
            id: self.id(),
            name: self.name(),
            family: self.family.name(),
            description: if self.family.supports_edit() {
                "Image generation and image-to-image editing."
            } else {
                "Image generation."
            },
            repo: self.repo.clone(),
            file: self.components[0].part.file.clone(),
            license: self.license.clone(),
            size_bytes: self.size(),
            supports_edit: self.family.supports_edit(),
            repair_needed: false,
            width: size,
            height: size,
            components: self.component_entries(&HashMap::new()),
        }
    }

    fn component_entries(&self, footprints: &HashMap<&str, u64>) -> Vec<ImageCatalogComponent> {
        self.components
            .iter()
            .map(|component| ImageCatalogComponent {
                name: base_name(&component.part.file).into(),
                file: component.part.file.clone(),
                kind: component.kind,
                size_bytes: component.part.size_bytes,
                tensor_data_bytes: footprints.get(component.part.file.as_str()).copied(),
            })
            .collect()
    }

    fn size(&self) -> u64 {
        self.components
            .iter()
            .map(|component| component.part.size_bytes)
            .sum()
    }

    pub(super) fn job(&self, directory: &Path) -> DownloadJob {
        let primary = &self.components[0].part;
        let sha256 = self.id();
        let destination = directory
            .join(ROOT_DIR)
            .join(format!("image-{sha256}"))
            .join(base_name(&primary.file));
        DownloadJob {
            id: uuid::Uuid::new_v4().to_string(),
            repo: self.repo.clone(),
            file: primary.file.clone(),
            revision: self.revision.clone(),
            source_url: None,
            marketplace_source_id: Some(SOURCE_ID.into()),
            destination: destination.to_string_lossy().into_owned(),
            status: "queued".into(),
            downloaded_bytes: 0,
            total_bytes: self.size(),
            bytes_per_second: 0.0,
            component: None,
            verification: None,
            sha256,
            error: None,
        }
    }

    pub(super) fn group(&self) -> groups::SplitGroup {
        groups::SplitGroup {
            parts: self
                .components
                .iter()
                .map(|component| component.part.clone())
                .collect(),
            verified: vec![None; self.components.len()],
            image_recipe: Some(self.clone()),
        }
    }
}

fn name(file: &str) -> String {
    let file = base_name(file);
    file.rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_owned()
}

pub(super) fn validate_group(
    recipe: &Recipe,
    job: &DownloadJob,
    parts: &[groups::Part],
) -> Result<(), String> {
    recipe.validate()?;
    let directory = Path::new(&job.destination)
        .ancestors()
        .nth(3)
        .ok_or("Invalid image package destination")?;
    let expected = recipe.job(directory);
    if !directory.is_absolute()
        || job.source_url.is_some()
        || job.marketplace_source_id != expected.marketplace_source_id
        || job.repo != expected.repo
        || job.revision != expected.revision
        || job.file != expected.file
        || job.sha256 != expected.sha256
        || job.destination != expected.destination
        || parts
            .iter()
            .ne(recipe.components.iter().map(|component| &component.part))
    {
        return Err("The saved image package does not match its immutable manifest.".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Model(Family, bool),
    Vae(u64),
    TemporalVae(u64),
    Encoder(ComponentKind),
    LlmEncoder(TextEncoder),
    Unknown,
}

struct FileEvidence {
    layout: Layout,
    tensor_data_bytes: Option<u64>,
}

type InspectedFile = (groups::Part, Result<FileEvidence, String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextEncoder {
    Qwen25Vl7B,
    Qwen3_06B,
    Qwen3_4B,
    Qwen3_8B,
    Qwen3Vl8B,
    MistralSmall,
}

impl TextEncoder {
    fn label(self) -> &'static str {
        match self {
            Self::Qwen25Vl7B => "Qwen2.5-VL 7B text encoder",
            Self::Qwen3_06B => "Qwen3 0.6B text encoder",
            Self::Qwen3_4B => "Qwen3 4B text encoder",
            Self::Qwen3_8B => "Qwen3 8B text encoder",
            Self::Qwen3Vl8B => "Qwen3-VL 8B text encoder",
            Self::MistralSmall => "Mistral Small 3.2 text encoder",
        }
    }
}

/// Normalize dimensions to match logical GGUF order.
type Tensors = HashMap<String, [u64; 4]>;

fn layout(tensors: &Tensors, hint: &str, architecture: Option<&str>) -> Layout {
    let shape = |suffix: &str| {
        tensors.get(suffix).copied().or_else(|| {
            tensors
                .iter()
                .find(|(name, _)| {
                    name.strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.ends_with('.'))
                })
                .map(|(_, shape)| *shape)
        })
    };
    let matrix = |suffix: &str| shape(suffix).map(|shape| [shape[0], shape[1]]);
    let starts = |prefix: &str| tensors.keys().any(|name| name.starts_with(prefix));
    let contains = |needle: &str| tensors.keys().any(|name| name.contains(needle));
    let has = |suffix: &str| shape(suffix).is_some();
    let embedding = |prefix: &str, suffix: &str, dims: [u64; 2]| {
        tensors.iter().any(|(name, shape)| {
            name.contains(prefix) && name.ends_with(suffix) && shape[..2] == dims
        })
    };
    let ldm_unet = has("input_blocks.0.0.weight") && has("out.2.weight");
    let diffusers_unet = (starts("down_blocks.") || starts("unet.down_blocks."))
        && has("conv_in.weight")
        && has("conv_out.weight");
    if ldm_unet || diffusers_unet {
        let input = shape("input_blocks.0.0.weight").or_else(|| {
            tensors
                .get("conv_in.weight")
                .or_else(|| tensors.get("unet.conv_in.weight"))
                .copied()
        });
        // Inpaint and Pix2Pix have 9 and 8 channels respectively, and
        // require inputs the text/image generation API does not send.
        if !input.is_some_and(|shape| shape[2] == 4) {
            return Layout::Unknown;
        }
        let context_width = tensors
            .iter()
            .filter_map(|(name, shape)| name.ends_with(".attn2.to_k.weight").then_some(shape[0]))
            .max();
        let family = match context_width {
            Some(768) => Family::Sd1,
            Some(1024) => Family::Sd2,
            Some(2048) if has("label_emb.0.0.weight") || has("add_embedding.linear_1.weight") => {
                if hint.contains("sdxl-turbo") || hint.contains("sd_xl_turbo") {
                    Family::SdxlTurbo
                } else {
                    Family::Sdxl
                }
            }
            _ => return Layout::Unknown,
        };
        let text_encoders = match family {
            Family::Sd1 => {
                contains("cond_stage_model.")
                    && matrix("token_embedding.weight") == Some([768, 49_408])
            }
            Family::Sd2 => {
                contains("cond_stage_model.")
                    && matrix("token_embedding.weight") == Some([1024, 49_408])
            }
            _ => {
                contains("conditioner.embedders.0.") && contains("conditioner.embedders.1.")
                    || contains("cond_stage_model.0.") && contains("cond_stage_model.1.")
            }
        };
        let combined = text_encoders
            && has("first_stage_model.decoder.conv_in.weight")
            && has("first_stage_model.encoder.conv_in.weight");
        if combined || family != Family::Sd2 {
            return Layout::Model(family, combined);
        }
    }

    if has("joint_blocks.0.context_block.attn.qkv.weight")
        && has("joint_blocks.0.x_block.attn.qkv.weight")
    {
        let complete = has("first_stage_model.decoder.conv_in.weight")
            && has("first_stage_model.encoder.conv_in.weight")
            && embedding("clip_l.", "token_embedding.weight", [768, 49_408])
            && embedding("clip_g.", "token_embedding.weight", [1280, 49_408])
            && embedding("t5xxl.", "shared.weight", [4096, 32_128]);
        return Layout::Model(Family::Sd3, complete);
    }

    if matrix("img_in.weight") == Some([64, 4096])
        && has("txt_in.text_norm.weight")
        && has("transformer_blocks.0.attn.to_q.weight")
    {
        let turbo = filename_tag(hint, "turbo");
        return Layout::Model(
            if turbo {
                Family::QwenImage21Turbo
            } else {
                Family::QwenImage21
            },
            false,
        );
    }
    if matrix("img_in.weight") == Some([64, 3072])
        && matrix("txt_in.weight") == Some([3584, 3072])
        && has("transformer_blocks.0.img_mod.1.weight")
        && !has("time_text_embed.addition_t_embedding.weight")
    {
        return Layout::Model(Family::QwenImage, false);
    }
    if has("llm_adapter.blocks.0.cross_attn.q_proj.weight")
        && has("blocks.0.adaln_modulation_cross_attn.1.weight")
    {
        return Layout::Model(Family::Anima, false);
    }

    if has("double_stream_modulation_img.lin.weight")
        && (contains("double_blocks.0.") || contains("single_transformer_blocks.0."))
        && matrix("img_in.weight").is_some_and(|[input, _]| input == 128)
    {
        let text_width = matrix("txt_in.weight").map(|[input, _]| input);
        if let Some(family) = match (has("single_blocks.47.linear1.weight"), text_width) {
            (true, Some(15_360)) => Some(Family::Flux2),
            (false, Some(7680)) => Some(Family::Flux2Klein4),
            (false, Some(12_288)) => Some(Family::Flux2Klein9),
            _ => None,
        } {
            return Layout::Model(family, false);
        }
    }
    if (contains("double_blocks.0.") || contains("single_transformer_blocks.0."))
        && (matrix("txt_in.weight") == Some([4096, 3072])
            || matrix("context_embedder.weight") == Some([4096, 3072]))
        && !contains("double_stream_modulation_img.")
        && !contains("img_mlp.gate_proj.")
        && (matrix("img_in.weight") == Some([64, 3072])
            || matrix("x_embedder.weight") == Some([64, 3072]))
    {
        if has("distilled_guidance_layer.in_proj.weight") && !contains("nerf_final_layer_conv.") {
            return Layout::Model(Family::Chroma, false);
        }
        if contains("distilled_guidance_layer.") || contains("nerf_final_layer_conv.") {
            return Layout::Unknown;
        }
        let distilled =
            has("guidance_in.in_layer.weight") || has("guidance_embedder.linear_1.weight");
        return Layout::Model(
            if distilled {
                Family::Flux1
            } else {
                Family::Flux1Schnell
            },
            false,
        );
    }

    if matrix("cap_embedder.1.weight") == Some([2560, 3840])
        && contains("noise_refiner.0.")
        && contains("context_refiner.0.")
        && !contains("local_decoder.")
        && !contains("connector.layers.0.")
    {
        return Layout::Model(
            if hint.contains("turbo") {
                Family::ZImageTurbo
            } else {
                Family::ZImage
            },
            false,
        );
    }

    if has("encoder.conv_in.weight") && has("decoder.conv_in.weight") {
        return Layout::Vae(shape("decoder.conv_in.weight").map_or(0, |shape| shape[2]));
    }
    if has("encoder.conv1.weight") && has("decoder.conv1.weight") && has("decoder.head.2.weight") {
        return Layout::TemporalVae(shape("decoder.conv1.weight").map_or(0, |shape| shape[3]));
    }
    if let Some(shape) = matrix("token_embedding.weight") {
        if shape == [768, 49_408] {
            return Layout::Encoder(ComponentKind::ClipL);
        }
        if shape == [1280, 49_408] {
            return Layout::Encoder(ComponentKind::ClipG);
        }
    }
    if (has("encoder.block.0.layer.0.SelfAttention.q.weight") || has("enc.blk.0.attn_q.weight"))
        && matches!(
            matrix("shared.weight").or_else(|| matrix("token_embd.weight")),
            Some([4096, 32128])
        )
    {
        return Layout::Encoder(ComponentKind::T5xxl);
    }
    let tokens = matrix("model.embed_tokens.weight").or_else(|| matrix("token_embd.weight"));
    let has_q_norm =
        has("model.layers.0.self_attn.q_norm.weight") || has("blk.0.attn_q_norm.weight");
    let vision = contains("visual.blocks.0.") || architecture == Some("qwen3vl");
    if let Some(encoder) = match (tokens, has_q_norm, vision) {
        (Some([1024, 151_936]), true, false) => Some(TextEncoder::Qwen3_06B),
        (Some([2560, 151_936]), true, false) => Some(TextEncoder::Qwen3_4B),
        (Some([4096, 151_936]), true, true) => Some(TextEncoder::Qwen3Vl8B),
        (Some([4096, 151_936]), true, false) => Some(TextEncoder::Qwen3_8B),
        (Some([3584, 152_064]), false, true) => Some(TextEncoder::Qwen25Vl7B),
        (Some([3584, 152_064]), false, false) if architecture == Some("qwen2vl") => {
            Some(TextEncoder::Qwen25Vl7B)
        }
        (Some([5120, 131_072]), _, _)
            if architecture == Some("mistral3")
                || has("model.layers.29.self_attn.q_proj.weight")
                || has("blk.29.attn_q.weight") =>
        {
            Some(TextEncoder::MistralSmall)
        }
        _ => None,
    } {
        return Layout::LlmEncoder(encoder);
    }
    Layout::Unknown
}

fn safetensors_layout(bytes: &[u8], payload_bytes: u64, hint: &str) -> Result<Layout, String> {
    let tensors: BTreeMap<String, Value> = serde_json::from_slice(bytes)
        .map_err(|_| "The Safetensors header contains invalid JSON.")?;
    let mut offsets = Vec::new();
    let mut dimensions = Tensors::with_capacity(tensors.len());
    for (name, tensor) in tensors {
        if name == "__metadata__" {
            continue;
        }
        let shape = tensor["shape"]
            .as_array()
            .ok_or("A Safetensors tensor has no shape.")?;
        let offsets_pair = tensor["data_offsets"]
            .as_array()
            .filter(|offsets| offsets.len() == 2)
            .ok_or("A Safetensors tensor has no data range.")?;
        let (start, end) = offsets_pair[0]
            .as_u64()
            .zip(offsets_pair[1].as_u64())
            .filter(|(start, end)| start <= end && *end <= payload_bytes)
            .ok_or("A Safetensors tensor is outside the file.")?;
        let scalar_bytes: u64 = match tensor["dtype"].as_str() {
            Some("F16" | "BF16") => 2,
            Some("F32" | "I32") => 4,
            Some("F64" | "I64") => 8,
            Some("F8_E4M3" | "F8_E5M2" | "I8" | "U8") => 1,
            _ => {
                return Err(
                    "The image runtime does not support a data type in this Safetensors file."
                        .into(),
                );
            }
        };
        let bytes = shape
            .iter()
            .try_fold(scalar_bytes, |bytes, dim| bytes.checked_mul(dim.as_u64()?));
        // The pinned engine accepts 5-D convolution weights and folds the
        // leading dimensions for GGML. Keep the four innermost dimensions
        // here, including input channels in the 3-D VAE convolutions.
        if shape.len() > 5 || bytes != Some(end - start) {
            return Err("A Safetensors tensor's data range does not match its dimensions.".into());
        }
        offsets.push((start, end));
        let mut dims = [1; 4];
        for (dimension, value) in dims.iter_mut().zip(shape.iter().rev()) {
            *dimension = value
                .as_u64()
                .ok_or("Invalid Safetensors tensor dimension")?;
        }
        dimensions.insert(name, dims);
    }
    offsets.sort_unstable();
    let mut end = 0;
    for (start, next) in offsets {
        if start != end {
            return Err("The Safetensors tensor ranges overlap or have missing data.".into());
        }
        end = next;
    }
    if end != payload_bytes || dimensions.is_empty() {
        return Err("The Safetensors header does not describe the complete weight file.".into());
    }
    Ok(layout(&dimensions, hint, None))
}

fn gguf_layout(metadata: crate::gguf::Metadata, total: u64, hint: &str) -> Result<Layout, String> {
    metadata.validate_weight_span(total)?;
    if metadata.split_count.is_some_and(|count| count > 1) {
        return Err(
            "This image runtime requires an unsplit weight file for each component.".into(),
        );
    }
    if let Some(reason) = metadata.compatibility_error {
        return Err(reason);
    }
    Ok(layout(
        &metadata.tensor_dimensions,
        hint,
        metadata.architecture.as_deref(),
    ))
}

pub(super) fn recognizes_gguf_image(metadata: &crate::gguf::Metadata, name: &str) -> bool {
    !metadata.tensor_dimensions.is_empty()
        && !matches!(
            layout(
                &metadata.tensor_dimensions,
                &name.to_ascii_lowercase(),
                metadata.architecture.as_deref(),
            ),
            Layout::Unknown
        )
}

fn header_length(prefix: [u8; 8], total: u64) -> Result<u64, String> {
    let length = u64::from_le_bytes(prefix);
    if length == 0 || length > SAFETENSORS_HEADER_LIMIT || length.saturating_add(8) >= total {
        return Err(
            "The Safetensors header length is invalid or exceeds the inspection limit.".into(),
        );
    }
    Ok(length)
}

async fn range(
    client: &Client,
    url: &url::Url,
    start: u64,
    end: u64,
    total: u64,
) -> Result<Vec<u8>, String> {
    let response = client
        .get(url.clone())
        .header(header::RANGE, format!("bytes={start}-{end}"))
        .header(header::ACCEPT_ENCODING, "identity")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Image header request failed: {e}"))?;
    let length = validate_inspection_range(
        response.status(),
        response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok()),
        response.content_length(),
        start,
        end,
        total,
    )? as usize;
    let mut bytes = Vec::with_capacity(length);
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if bytes.len() + chunk.len() > length {
            return Err("The server exceeded the requested image header range.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() != length {
        return Err("The image header response was truncated.".into());
    }
    Ok(bytes)
}

async fn inspect(
    client: &Client,
    repo: &str,
    revision: &str,
    part: &groups::Part,
) -> Result<FileEvidence, String> {
    if is_indexed_safetensors_shard(&part.file) {
        return Err(INDEXED_SHARD.into());
    }
    let mut url = url::Url::parse("https://huggingface.co/").unwrap();
    url.path_segments_mut()
        .map_err(|_| "Invalid image weight URL")?
        .pop_if_empty()
        .extend(repo.split('/'))
        .push("resolve")
        .push(revision)
        .extend(part.file.split('/'));
    let hint = format!("{repo}/{}", part.file).to_ascii_lowercase();
    let total = part.size_bytes;
    if part.file.to_ascii_lowercase().ends_with(".gguf") {
        let (metadata, _) = inspect_header_metadata(
            client,
            url,
            total,
            MAX_INSPECTION_BYTES,
            128 * 1024,
            Some(&part.file),
            true,
        )
        .await?;
        let tensor_data_bytes = metadata.memory_metadata.tensor_data_bytes;
        return Ok(FileEvidence {
            layout: gguf_layout(metadata, total, &hint)?,
            tensor_data_bytes,
        });
    }
    if total < 10 {
        return Err("The file is too small to contain Safetensors weights.".into());
    }
    let prefix = range(client, &url, 0, 7, total).await?;
    let length = header_length(
        prefix
            .try_into()
            .map_err(|_| "Invalid Safetensors header prefix")?,
        total,
    )?;
    let bytes = range(client, &url, 8, 7 + length, total).await?;
    let tensor_data_bytes = total - 8 - length;
    Ok(FileEvidence {
        layout: safetensors_layout(&bytes, tensor_data_bytes, &hint)?,
        tensor_data_bytes: Some(tensor_data_bytes),
    })
}

pub(super) fn verify_local(path: &Path, recipe: &Recipe, index: usize) -> Result<u64, String> {
    use std::io::Read;
    let component = recipe
        .components
        .get(index)
        .ok_or("Unknown image component.")?;
    if is_indexed_safetensors_shard(&component.part.file) {
        return Err(INDEXED_SHARD.into());
    }
    let total = component.part.size_bytes;
    let hint = format!("{}/{}", recipe.repo, component.part.file).to_ascii_lowercase();
    let (layout, bytes) = if component.part.file.to_ascii_lowercase().ends_with(".gguf") {
        let metadata = crate::gguf::read_metadata(path, true)?;
        let bytes = metadata.header_bytes;
        (gguf_layout(metadata, total, &hint)?, bytes)
    } else {
        let mut file = groups::read_regular(path)?;
        let mut prefix = [0; 8];
        file.read_exact(&mut prefix).map_err(|e| e.to_string())?;
        let length = header_length(prefix, total)?;
        let mut bytes = vec![0; length as usize];
        file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
        (
            safetensors_layout(&bytes, total - 8 - length, &hint)?,
            length + 8,
        )
    };
    let matches = match component.kind {
        ComponentKind::Model => layout == Layout::Model(recipe.family, recipe.complete_checkpoint),
        role => accepts(recipe.family, role, layout),
    };
    if !matches {
        return Err(format!(
            "The verified file does not contain the expected {}.",
            component.kind.label()
        ));
    }
    Ok(bytes)
}

fn accepts(family: Family, role: ComponentKind, layout: Layout) -> bool {
    match layout {
        Layout::Vae(channels) => role == ComponentKind::Vae && family.accepts_vae(channels),
        Layout::TemporalVae(channels) => {
            role == ComponentKind::Vae
                && match family {
                    Family::QwenImage | Family::Anima => channels == 16,
                    Family::QwenImage21 | Family::QwenImage21Turbo => channels == 64,
                    _ => false,
                }
        }
        Layout::Encoder(kind) => kind == role,
        Layout::LlmEncoder(kind) => {
            role == ComponentKind::TextEncoder && family.text_encoder() == Some(kind)
        }
        _ => false,
    }
}

fn auxiliary_path(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    let file = base_name(&lower);
    lower.rsplit_once('/').is_some_and(|(parent, _)| {
        parent.split('/').any(|part| {
            matches!(
                part,
                "vae"
                    | "text_encoder"
                    | "text_encoder_2"
                    | "text_encoders"
                    | "safety_checker"
                    | "controlnet"
                    | "loras"
                    | "model_patches"
                    | "clip"
                    | "clip_vision"
            )
        })
    }) || [
        "vae", "ae.", "clip_", "clip-", "t5", "qwen3", "qwen_3_", "mmproj",
    ]
    .iter()
    .any(|prefix| file.starts_with(prefix))
}

fn variant(stem: &str) -> (&str, Option<&'static str>) {
    for (suffix, precision) in [
        ("bf16", "bf16"),
        ("fp16", "f16"),
        ("f16", "f16"),
        ("fp32", "f32"),
        ("f32", "f32"),
        ("fp8", "fp8"),
        ("nvfp4", "fp4"),
        ("fp4", "fp4"),
        ("int8", "int8"),
        ("q8_0", "q8_0"),
        ("q6_k", "q6_k"),
        ("q5_k_m", "q5_k_m"),
        ("q4_k_m", "q4_k_m"),
        ("q4_k_s", "q4_k_s"),
        ("q4_k", "q4_k"),
        ("q4_0", "q4_0"),
    ] {
        if let Some((prefix, after)) = stem.rsplit_once(suffix) {
            let separator = |character: char| matches!(character, '.' | '_' | '-');
            if prefix.ends_with(separator) && (after.is_empty() || after.starts_with(separator)) {
                return (prefix.trim_end_matches(separator), Some(precision));
            }
        }
    }
    (stem, None)
}

fn path_score(primary: &str, auxiliary: &str) -> (usize, bool) {
    let primary_folder = primary.rsplit_once('/').map_or("", |(folder, _)| folder);
    let auxiliary_folder = auxiliary.rsplit_once('/').map_or("", |(folder, _)| folder);
    let depth = primary_folder
        .split('/')
        .zip(auxiliary_folder.split('/'))
        .take_while(|(a, b)| !a.is_empty() && a == b)
        .count();
    let primary = name(primary).to_ascii_lowercase();
    let auxiliary = name(auxiliary).to_ascii_lowercase();
    let precision = variant(&primary).1;
    (
        depth,
        precision.is_some() && precision == variant(&auxiliary).1,
    )
}

fn component_choices(
    family: Family,
    role: ComponentKind,
    primary: &groups::Part,
    inspected: &[InspectedFile],
) -> Result<Vec<groups::Part>, String> {
    let mut candidates: Vec<_> = inspected
        .iter()
        .filter(|(part, result)| {
            part.file != primary.file
                && result
                    .as_ref()
                    .is_ok_and(|evidence| accepts(family, role, evidence.layout))
        })
        .map(|(part, _)| (path_score(&primary.file, &part.file), part))
        .collect();
    candidates.sort_unstable_by(|(score_a, a), (score_b, b)| {
        score_b.cmp(score_a).then_with(|| a.file.cmp(&b.file))
    });
    let Some((score, selected)) = candidates.first() else {
        let component = if role == ComponentKind::TextEncoder {
            family
                .text_encoder()
                .map_or(role.label(), TextEncoder::label)
        } else {
            role.label()
        };
        return Err(format!(
            "This revision does not contain a verified compatible {component}."
        ));
    };
    let tied: Vec<_> = candidates
        .iter()
        .take_while(|(next, _)| next == score)
        .map(|(_, part)| *part)
        .collect();
    if tied.iter().any(|part| part.sha256 != selected.sha256) {
        // When the publisher provides an unqualified weight plus alternate
        // precisions of that same file, the unqualified weight is the default.
        // Never use this to pick between unrelated encoders or directories.
        let default = tied
            .iter()
            .copied()
            .find(|part| variant(&name(&part.file).to_ascii_lowercase()).1.is_none());
        if let Some(default) = default {
            let folder = Path::new(&default.file).parent();
            let default_stem = name(&default.file).to_ascii_lowercase();
            if tied.iter().all(|part| {
                part.sha256 == default.sha256
                    || (Path::new(&part.file).parent() == folder && {
                        let stem = name(&part.file).to_ascii_lowercase();
                        let (base, precision) = variant(&stem);
                        precision.is_some() && base == default_stem
                    })
            }) {
                return Ok(vec![default.clone()]);
            }
        }
        let mut hashes = HashSet::new();
        return Ok(tied
            .into_iter()
            .filter(|part| hashes.insert((&part.sha256, part.size_bytes)))
            .cloned()
            .collect());
    }
    Ok(vec![(*selected).clone()])
}

fn plans(
    repo: &str,
    revision: &str,
    license: &str,
    primary: &groups::Part,
    family: Family,
    complete_checkpoint: bool,
    inspected: &[InspectedFile],
) -> Result<Vec<Recipe>, String> {
    let mut packages = vec![vec![Component {
        kind: ComponentKind::Model,
        part: primary.clone(),
    }]];
    if !complete_checkpoint {
        for kind in family.roles() {
            let choices = component_choices(family, *kind, primary, inspected)?;
            if packages.len() * choices.len() > MAX_PACKAGE_CHOICES {
                return Err("This revision has too many equally compatible component combinations. Choose a repository with a more specific package.".into());
            }
            packages = packages
                .into_iter()
                .flat_map(|package| {
                    choices.iter().map(move |part| {
                        let mut components = package.clone();
                        components.push(Component {
                            kind: *kind,
                            part: part.clone(),
                        });
                        components
                    })
                })
                .collect();
        }
    }
    packages
        .into_iter()
        .map(|components| {
            let recipe = Recipe {
                repo: repo.into(),
                revision: revision.into(),
                license: license.into(),
                family,
                complete_checkpoint,
                components,
            };
            recipe.validate()?;
            Ok(recipe)
        })
        .collect()
}

fn weight_files(model: &Value) -> Result<Vec<groups::Part>, String> {
    let files = model["siblings"]
        .as_array()
        .ok_or("The repository response has no file list.")?;
    let mut parts = files
        .iter()
        .filter_map(|file| {
            let name = file["rfilename"].as_str()?;
            validate_file(name).ok()?;
            // The size and SHA must describe the large-file object, never the
            // Git LFS pointer or an unpinned third-party link from the model card.
            let sha = file["lfs"]["sha256"].as_str().filter(|sha| hex(sha, 64))?;
            let size_bytes = file["lfs"]["size"].as_u64().filter(|size| *size > 0)?;
            Some(groups::Part {
                file: name.into(),
                size_bytes,
                sha256: sha.to_ascii_lowercase(),
            })
        })
        .collect::<Vec<_>>();
    parts.sort_unstable_by(|a, b| a.file.cmp(&b.file));
    if parts.windows(2).any(|pair| pair[0].file == pair[1].file) {
        return Err("The repository returned duplicate image weight paths.".into());
    }
    if parts.len() > MAX_WEIGHT_FILES {
        return Err("This repository lists too many image weight files to verify safely.".into());
    }
    Ok(parts)
}

async fn inspect_files(
    client: &Client,
    repo: &str,
    revision: &str,
    parts: Vec<groups::Part>,
) -> Vec<InspectedFile> {
    let deadline = tokio::time::Instant::now() + IMAGE_INSPECTION_TIMEOUT;
    let mut inspected: Vec<_> = futures_util::stream::iter(parts)
        .map(|part| async move {
            let result = tokio::time::timeout_at(deadline, inspect(client, repo, revision, &part))
                .await
                .unwrap_or_else(|_| {
                    Err(
                        "Image header inspection timed out. Reopen this repository to retry."
                            .into(),
                    )
                });
            (part, result)
        })
        .buffer_unordered(8)
        .collect()
        .await;
    inspected.sort_unstable_by(|(left, _), (right, _)| left.file.cmp(&right.file));
    inspected
}

fn license(model: &Value) -> &str {
    model["cardData"]["license_name"]
        .as_str()
        .or_else(|| model["cardData"]["license"].as_str())
        .filter(|license| license.len() <= 256)
        .unwrap_or("")
}

pub async fn options(client: &Client, repo: &str) -> Result<Vec<ImageDownloadOption>, String> {
    let model = hub_repository(client, repo, None).await?;
    let revision = model["sha"]
        .as_str()
        .filter(|sha| hex(sha, 40))
        .ok_or("Repository response has no immutable revision.")?;
    let files = weight_files(&model)?;
    let inspected = inspect_files(client, repo, revision, files).await;
    let footprints = inspected
        .iter()
        .filter_map(|(part, result)| {
            Some((part.file.as_str(), result.as_ref().ok()?.tensor_data_bytes?))
        })
        .collect();
    let mut options = Vec::new();
    for (part, result) in &inspected {
        let result = result.as_ref().map(|evidence| evidence.layout);
        let (family, complete_checkpoint) = match result {
            Ok(Layout::Model(family, complete)) => (Some(family), Some(complete)),
            _ => (None, None),
        };
        let planned = match result {
            Ok(Layout::Model(family, complete)) => plans(
                repo,
                revision,
                license(&model),
                part,
                family,
                complete,
                &inspected,
            ),
            Ok(
                Layout::Vae(_)
                | Layout::TemporalVae(_)
                | Layout::Encoder(_)
                | Layout::LlmEncoder(_),
            ) => continue,
            _ if auxiliary_path(&part.file) => continue,
            Ok(Layout::Unknown) => Err(UNKNOWN_LAYOUT.into()),
            Err(reason) => Err(reason.clone()),
        };
        let (id, size_bytes, components, packages, reason) = match planned {
            Ok(mut recipes) if recipes.len() == 1 => {
                let recipe = recipes.pop().expect("one verified recipe");
                (
                    recipe.id(),
                    recipe.size(),
                    recipe.component_entries(&footprints),
                    Vec::new(),
                    None,
                )
            }
            Ok(recipes) => (
                part.sha256.clone(),
                part.size_bytes,
                Vec::new(),
                recipes
                    .iter()
                    .map(|recipe| ImageDownloadPackage {
                        id: recipe.id(),
                        size_bytes: recipe.size(),
                        components: recipe.component_entries(&footprints),
                    })
                    .collect(),
                None,
            ),
            Err(reason) => (
                part.sha256.clone(),
                part.size_bytes,
                Vec::new(),
                Vec::new(),
                Some(reason),
            ),
        };
        options.push(ImageDownloadOption {
            id,
            name: name(&part.file),
            repo: repo.into(),
            file: part.file.clone(),
            revision: revision.into(),
            size_bytes,
            supports_edit: family.is_some_and(Family::supports_edit),
            components,
            family: family.map(Family::name),
            width: family.map(|family| family.defaults(&part.file).0),
            height: family.map(|family| family.defaults(&part.file).0),
            complete_checkpoint,
            packages,
            reason,
        });
    }
    options.sort_by_key(|option| option.reason.is_some());
    Ok(options)
}

pub async fn start(
    downloads: Arc<Downloads>,
    client: Client,
    directory: PathBuf,
    repo: String,
    file: String,
    revision: String,
    id: String,
) -> Result<DownloadJob, String> {
    downloads.require_ready()?;
    if !directory.is_absolute() {
        return Err("Choose an absolute download folder first.".into());
    }
    validate_file(&file)?;
    if !hex(&revision, 40) || !hex(&id, 64) {
        return Err("Select a verified image package at an immutable repository revision.".into());
    }
    let model = hub_repository(&client, &repo, Some(&revision)).await?;
    let mut parts = weight_files(&model)?;
    let index = parts
        .iter()
        .position(|part| part.file == file)
        .ok_or("The pinned repository file has no verified size and SHA-256.")?;
    let primary = parts.remove(index);
    let inspected_primary = tokio::time::timeout(
        IMAGE_INSPECTION_TIMEOUT,
        inspect(&client, &repo, &revision, &primary),
    )
    .await
    .map_err(|_| "Image header inspection timed out. Retry the download.")??;
    let Layout::Model(family, complete) = inspected_primary.layout else {
        return Err(UNKNOWN_LAYOUT.into());
    };
    let inspected = if complete {
        Vec::new()
    } else {
        inspect_files(&client, &repo, &revision, parts).await
    };
    let recipe = plans(
        &repo,
        &revision,
        license(&model),
        &primary,
        family,
        complete,
        &inspected,
    )?.into_iter().find(|recipe| recipe.id() == id)
        .ok_or("The verified image package changed. Reopen the repository and review its files before downloading.")?;
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|e| e.to_string())?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    groups::create_safe_parent(&directory, &directory.join(ROOT_DIR))?;
    let job = recipe.job(&directory);
    let group = recipe.group();
    if groups::published_matches_receipt(&job, &group) {
        return Err("This image model is already available locally.".into());
    }
    groups::register_with_queue(downloads, client, job, group, false, true).await
}

fn roots(settings: &crate::settings::Settings) -> impl Iterator<Item = &Path> {
    std::iter::once(settings.download_directory.as_str())
        .chain(
            settings
                .model_directories
                .iter()
                .map(String::as_str)
                .filter(|directory| *directory != settings.download_directory),
        )
        .filter(|directory| !directory.is_empty())
        .map(Path::new)
}

fn installed_recipe(root: &Path, id: &str) -> Option<Recipe> {
    if !hex(id, 64) {
        return None;
    }
    let path = root.join(ROOT_DIR).join(format!("image-{id}"));
    let recipe = groups::image_marker(&path).ok()?;
    recipe.validate().ok()?;
    (recipe.id() == id).then_some(recipe)
}

fn installed_recipes(root: &Path) -> impl Iterator<Item = Recipe> + '_ {
    let packages = root.join(ROOT_DIR);
    std::fs::symlink_metadata(&packages)
        .ok()
        .filter(groups::real_directory)
        .and_then(|_| std::fs::read_dir(packages).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(move |entry| {
            let name = entry.file_name();
            installed_recipe(root, name.to_str()?.strip_prefix("image-")?)
        })
}

fn installed(directory: &Path) -> Vec<ImageCatalogEntry> {
    let Ok(directory) = directory.canonicalize() else {
        return Vec::new();
    };
    installed_recipes(&directory)
        .filter_map(|recipe| {
            let job = recipe.job(&directory);
            let group = recipe.group();
            let mut entry = recipe.entry();
            if !groups::published_matches_receipt(&job, &group) {
                entry.repair_needed = groups::repairable_publication(&job, &group);
                if !entry.repair_needed {
                    return None;
                }
            }
            Some(entry)
        })
        .collect()
}

pub(crate) fn library_installed(settings: &crate::settings::Settings) -> Vec<ImageCatalogEntry> {
    let mut seen = HashSet::new();
    let mut entries: Vec<_> = roots(settings).flat_map(installed).collect();
    entries.sort_by(|a, b| {
        a.repair_needed
            .cmp(&b.repair_needed)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    entries.retain(|entry| seen.insert(entry.id.clone()));
    entries
}

/// Paths required by enabled image profiles, including inaccessible packages.
/// Read the bounded, validated install receipt without requiring every weight
/// file to be readable, so diagnostics can identify the missing component.
pub(crate) fn profile_resource_paths(
    settings: &crate::settings::Settings,
    selected_profile: Option<&str>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for profile in settings.image_profiles.iter().filter(|profile| {
        selected_profile.is_none_or(|selection| {
            selection == profile.api_alias
                || selection.strip_prefix("image-profile:") == Some(profile.api_alias.as_str())
                || selection.strip_prefix("image:") == Some(profile.image_model_id.as_str())
        })
    }) {
        if !seen.insert(profile.image_model_id.as_str()) { continue; }
        let mut fallback = None;
        let mut found = None;
        for directory in roots(settings) {
            // Receipt fingerprints use the canonical package root, just as
            // library_resolve does (notably /var versus /private/var on macOS).
            let directory = directory.canonicalize().unwrap_or_else(|_| directory.to_owned());
            let Some(recipe) = installed_recipe(&directory, &profile.image_model_id) else { continue; };
            let job = recipe.job(&directory);
            let primary = PathBuf::from(&job.destination);
            let Ok(files) = recipe.components.iter().enumerate()
                .map(|(index, _)| recipe.filename(index).map(|name| primary.with_file_name(name)))
                .collect::<Result<Vec<_>, _>>() else { continue; };
            if groups::published_matches_receipt(&job, &recipe.group()) {
                found = Some(files);
                break;
            }
            if fallback.is_none() { fallback = Some(files); }
        }
        if let Some(files) = found.or(fallback) {
            paths.extend(files);
        } else if let Some(root) = roots(settings).next() {
            // The expected package location still identifies its mount when
            // an encrypted volume or its manifest is currently unavailable.
            paths.push(root.join(ROOT_DIR).join(format!("image-{}", profile.image_model_id)));
        }
    }
    paths
}

pub(crate) fn library_resolve(
    settings: &crate::settings::Settings,
    id: &str,
) -> Result<InstalledImageModel, String> {
    roots(settings)
        .find_map(|directory| resolve(directory, id).ok())
        .ok_or_else(|| "Download the complete image model from Models before using it.".into())
}

pub(crate) fn library_removal_root<'a>(
    settings: &'a crate::settings::Settings,
    id: &str,
) -> Result<&'a Path, String> {
    let mut repairable = None;
    for directory in roots(settings) {
        let Ok(root) = directory.canonicalize() else {
            continue;
        };
        let Some(recipe) = installed_recipe(&root, id) else {
            continue;
        };
        let job = recipe.job(&root);
        let group = recipe.group();
        if groups::published_matches_receipt(&job, &group) {
            return Ok(directory);
        }
        if repairable.is_none() && groups::repairable_publication(&job, &group) {
            repairable = Some(directory);
        }
    }
    repairable.ok_or_else(|| {
        "This image model could not be found in the configured model folders.".into()
    })
}

pub(crate) struct StagedModelRemoval(groups::StagedRemoval);

impl StagedModelRemoval {
    pub(crate) fn prepare(settings: &crate::settings::Settings, id: &str) -> Result<Self, String> {
        let root = library_removal_root(settings, id)?.canonicalize().map_err(|error| error.to_string())?;
        let recipe = installed_recipe(&root, id).ok_or("The image model's installed manifest is unavailable")?;
        groups::StagedRemoval::prepare(&recipe.job(&root), &recipe.group()).map(Self)
    }

    pub(crate) fn finish(self) -> Result<(), String> { self.0.finish() }
}

/// Queue records belong to the desktop even when a headless owner deleted the
/// package. Retire only completed/stopped records for this exact image bundle.
pub(crate) fn finish_removal(downloads: &Downloads, id: &str) -> Result<(), String> {
    downloads.require_ready()?;
    let ids: Vec<_> = downloads.groups.lock().map_err(lock_err)?.iter()
        .filter_map(|(job_id, group)| group.image_recipe.as_ref().filter(|recipe| recipe.id() == id).map(|_| job_id.clone()))
        .collect();
    let mut jobs = downloads.jobs.lock().map_err(lock_err)?;
    let mut groups = downloads.groups.lock().map_err(lock_err)?;
    for job_id in ids {
        if jobs.get(&job_id).is_some_and(|job| active(&job.status)) { continue; }
        jobs.remove(&job_id);
        groups.remove(&job_id);
    }
    drop(groups);
    drop(jobs);
    downloads.persist()
}

pub(crate) fn check_removal(downloads: &Downloads, id: &str) -> Result<(), String> {
    let ids: HashSet<_> = downloads.groups.lock().map_err(lock_err)?.iter()
        .filter_map(|(job_id, group)| group.image_recipe.as_ref().filter(|recipe| recipe.id() == id).map(|_| job_id.clone())).collect();
    let active_job = downloads.jobs.lock().map_err(lock_err)?.values().any(|job| ids.contains(&job.id) && active(&job.status));
    let pausing = downloads.cancellations.lock().map_err(lock_err)?.keys().any(|job_id| ids.contains(job_id));
    if active_job || pausing {
        return Err("Wait for the image download to stop before removing the model.".into());
    }
    Ok(())
}

fn resolve(directory: &Path, id: &str) -> Result<InstalledImageModel, String> {
    let directory = directory
        .canonicalize()
        .map_err(|_| "The model download folder is unavailable.")?;
    let recipe = installed_recipe(&directory, id)
        .ok_or("The image model does not have a valid installed manifest.")?;
    let job = recipe.job(&directory);
    if !groups::published_matches_receipt(&job, &recipe.group()) {
        return Err("Download the complete image model from Models before using it.".into());
    }
    let weights = PathBuf::from(job.destination);
    let part = |kind| {
        recipe
            .components
            .iter()
            .position(|part| part.kind == kind)
            .and_then(|index| recipe.filename(index).ok())
            .map(|filename| weights.with_file_name(filename))
    };
    let (size, steps, guidance) = recipe.family.defaults(&recipe.components[0].part.file);
    Ok(InstalledImageModel {
        id: recipe.id(),
        name: recipe.name(),
        vae: part(ComponentKind::Vae),
        clip_l: part(ComponentKind::ClipL),
        clip_g: part(ComponentKind::ClipG),
        t5xxl: part(ComponentKind::T5xxl),
        text_encoder: part(ComponentKind::TextEncoder),
        weights,
        complete_checkpoint: recipe.complete_checkpoint,
        sigma_preset: recipe.family.sigma_preset(),
        width: size,
        height: size,
        steps,
        guidance,
        supports_edit: recipe.family.supports_edit(),
        size_bytes: job.total_bytes,
    })
}

pub(super) fn reusable_component(
    job: &DownloadJob,
    recipe: &Recipe,
    index: usize,
) -> Option<PathBuf> {
    let wanted = &recipe.components.get(index)?.part;
    let directory = Path::new(&job.destination).ancestors().nth(3)?;
    installed_recipes(directory).find_map(|existing| {
        if existing == *recipe {
            return None;
        }
        let index = existing.components.iter().position(|component| {
            component.part.sha256 == wanted.sha256 && component.part.size_bytes == wanted.size_bytes
        })?;
        let filename = existing.filename(index).ok()?;
        let job = existing.job(directory);
        groups::published_matches_receipt(&job, &existing.group())
            .then(|| Path::new(&job.destination).with_file_name(filename))
    })
}

/// Cleanup for isolated download-integrity fixtures without a provider owner.
#[cfg(test)]
async fn remove_test_install(
    downloads: &Downloads,
    directory: &Path,
    id: &str,
) -> Result<(), String> {
    downloads.require_ready()?;
    let directory = directory
        .canonicalize()
        .map_err(|_| "The model download folder is unavailable.")?;
    let recipe = installed_recipe(&directory, id)
        .ok_or("The image model does not have a valid installed manifest.")?;
    let job = recipe.job(&directory);
    let _files = downloads.file_gate.lock().await;
    let previous = downloads
        .jobs
        .lock()
        .map_err(lock_err)?
        .values()
        .find(|item| item.destination == job.destination && item.sha256 == job.sha256)
        .cloned();
    if let Some(previous) = &previous {
        if active(&previous.status)
            || downloads
                .cancellations
                .lock()
                .map_err(lock_err)?
                .contains_key(&previous.id)
        {
            return Err("Wait for the image download to stop before removing the model.".into());
        }
    }
    let group = recipe.group();
    tokio::task::spawn_blocking(move || groups::remove_test_publication(&job, &group))
        .await
        .map_err(|error| error.to_string())??;
    if let Some(previous) = previous {
        downloads
            .jobs
            .lock()
            .map_err(lock_err)?
            .remove(&previous.id);
        downloads
            .groups
            .lock()
            .map_err(lock_err)?
            .remove(&previous.id);
        downloads.persist()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(file: &str, fingerprint: char) -> groups::Part {
        groups::Part {
            file: file.into(),
            size_bytes: 100,
            sha256: fingerprint.to_string().repeat(64),
        }
    }

    #[test]
    fn distinguishes_complete_image_checkpoint_from_inpainting_and_unknown_unets() {
        let mut tensors = Tensors::from([
            (
                "model.diffusion_model.input_blocks.0.0.weight".into(),
                [3, 3, 4, 320],
            ),
            ("model.diffusion_model.out.2.weight".into(), [3, 3, 320, 4]),
            (
                "model.diffusion_model.input_blocks.1.attn2.to_k.weight".into(),
                [768, 320, 1, 1],
            ),
            (
                "first_stage_model.decoder.conv_in.weight".into(),
                [3, 3, 4, 512],
            ),
            (
                "first_stage_model.encoder.conv_in.weight".into(),
                [3, 3, 3, 128],
            ),
            (
                "cond_stage_model.transformer.text_model.embeddings.token_embedding.weight".into(),
                [768, 49_408, 1, 1],
            ),
        ]);
        assert_eq!(layout(&tensors, "", None), Layout::Model(Family::Sd1, true));
        let input = tensors
            .get_mut("model.diffusion_model.input_blocks.0.0.weight")
            .unwrap();
        input[2] = 9;
        assert_eq!(layout(&tensors, "", None), Layout::Unknown);
        tensors
            .get_mut("model.diffusion_model.input_blocks.0.0.weight")
            .unwrap()[2] = 4;
        tensors
            .get_mut("model.diffusion_model.input_blocks.1.attn2.to_k.weight")
            .unwrap()[0] = 641;
        assert_eq!(layout(&tensors, "", None), Layout::Unknown);
    }

    #[test]
    fn rejects_invalid_safetensors_tensor_spans() {
        let header = |dtype, start, end| {
            serde_json::to_vec(&json!({
                "tensor": {"dtype":dtype,"shape":[1,2],"data_offsets":[start,end]}
            }))
            .unwrap()
        };
        assert_eq!(
            safetensors_layout(&header("F16", 0, 4), 4, "").unwrap(),
            Layout::Unknown
        );
        assert!(safetensors_layout(&header("F16", 0, 2), 2, "").is_err());
        assert!(safetensors_layout(&header("F16", 2, 6), 6, "").is_err());
        assert!(safetensors_layout(&header("Unknown", 0, 4), 4, "").is_err());
    }

    #[test]
    fn distinguishes_temporal_vae_from_same_width_spatial_vae() {
        // Shape layout follows the published Qwen Image VAE. Reduced kernels
        // keep this descriptor-only fixture independent of actual weights.
        let header = serde_json::to_vec(&json!({
            "decoder.conv1.weight": {"dtype":"BF16","shape":[1,16,1,1,1],"data_offsets":[0,32]},
            "encoder.conv1.weight": {"dtype":"BF16","shape":[1,3,1,1,1],"data_offsets":[32,38]},
            "decoder.head.2.weight": {"dtype":"BF16","shape":[1,1,1,1,1],"data_offsets":[38,40]}
        }))
        .unwrap();
        let temporal = safetensors_layout(&header, 40, "").unwrap();
        assert_eq!(temporal, Layout::TemporalVae(16));
        assert!(accepts(Family::QwenImage, ComponentKind::Vae, temporal));
        assert!(!accepts(Family::Flux1, ComponentKind::Vae, temporal));
        assert!(!accepts(
            Family::QwenImage,
            ComponentKind::Vae,
            Layout::Vae(16)
        ));
        assert!(is_indexed_safetensors_shard(
            "transformer/model-00001-of-00003.safetensors"
        ));
        assert!(!is_indexed_safetensors_shard(
            "transformer/model-00001-of-00001.safetensors"
        ));
    }

    #[test]
    fn package_exposes_verified_choices_when_compatible_components_tie() {
        let primary = part("weights/model-fp16.safetensors", 'a');
        let evidence = |layout| {
            Ok(FileEvidence {
                layout,
                tensor_data_bytes: Some(96),
            })
        };
        let mut others = vec![
            (
                part("vae/model-fp16.safetensors", 'b'),
                evidence(Layout::Vae(4)),
            ),
            (
                part("encoder/model-fp16.safetensors", 'c'),
                evidence(Layout::Encoder(ComponentKind::ClipL)),
            ),
            (
                part("encoder_2/model-fp16.safetensors", 'd'),
                evidence(Layout::Encoder(ComponentKind::ClipG)),
            ),
        ];
        let revision = "1".repeat(40);
        let package = |others: &[_]| {
            plans(
                "author/model",
                &revision,
                "apache-2.0",
                &primary,
                Family::Sdxl,
                false,
                others,
            )
        };
        let mut resolved = package(&others).unwrap();
        assert_eq!(resolved.len(), 1);
        let recipe = resolved.pop().unwrap();
        assert_eq!(recipe.components.len(), 4);
        assert_eq!(recipe.filename(1).unwrap(), "hstudio-aux-1.safetensors");
        assert_eq!(recipe.filename(2).unwrap(), "hstudio-aux-2.safetensors");
        let directory = std::env::temp_dir().canonicalize().unwrap();
        let mut job = recipe.job(&directory);
        let group = recipe.group();
        assert!(group.validate(&job).is_ok());
        job.destination = directory.join(&job.file).to_string_lossy().into_owned();
        assert!(group.validate(&job).is_err());
        others.push((
            part("other/model-fp16.safetensors", 'e'),
            evidence(Layout::Vae(4)),
        ));
        let choices = package(&others).unwrap();
        assert_eq!(choices.len(), 2);
        assert_eq!(
            choices[0].components[1].part.file,
            "other/model-fp16.safetensors"
        );
        assert_eq!(
            choices[1].components[1].part.file,
            "vae/model-fp16.safetensors"
        );
        assert_ne!(choices[0].id(), choices[1].id());
        others.pop();
        let _ = others.remove(1);
        assert!(package(&others).unwrap_err().contains("CLIP-L encoder"));
    }

    #[tokio::test]
    async fn bad_image_auxiliary_keeps_the_whole_package_unpublished() {
        fn weights(specs: &[(&str, &[u64])]) -> Vec<u8> {
            let mut offset = 0u64;
            let header: serde_json::Map<_, _> = specs
                .iter()
                .map(|(name, shape)| {
                    let next = offset + 2 * shape.iter().product::<u64>();
                    let metadata =
                        json!({"dtype":"F16","shape":shape,"data_offsets":[offset,next]});
                    offset = next;
                    ((*name).to_owned(), metadata)
                })
                .collect();
            let header = serde_json::to_vec(&header).unwrap();
            let mut file = (header.len() as u64).to_le_bytes().to_vec();
            file.extend_from_slice(&header);
            file.resize(file.len() + offset as usize, 0);
            file
        }
        fn component(kind: ComponentKind, file: &str, bytes: &[u8]) -> Component {
            Component {
                kind,
                part: groups::Part {
                    file: file.to_owned(),
                    size_bytes: bytes.len() as u64,
                    sha256: format!("{:x}", Sha256::digest(bytes)),
                },
            }
        }
        let primary = weights(&[
            ("input_blocks.0.0.weight", &[1, 4, 1, 1]),
            ("out.2.weight", &[4, 1, 1, 1]),
            ("input_blocks.1.attn2.to_k.weight", &[1, 768]),
        ]);
        let vae = weights(&[
            ("encoder.conv_in.weight", &[1, 3, 1, 1]),
            ("decoder.conv_in.weight", &[1, 4, 1, 1]),
        ]);
        let recipe = Recipe {
            repo: "author/image".into(),
            revision: "a".repeat(40),
            family: Family::Sd1,
            license: String::new(),
            complete_checkpoint: false,
            components: vec![
                component(ComponentKind::Model, "unet/model.safetensors", &primary),
                component(ComponentKind::Vae, "vae/model.safetensors", &vae),
                component(
                    ComponentKind::ClipL,
                    "text_encoder/model.safetensors",
                    b"right",
                ),
            ],
        };
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "hstudio-image-package-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&root).unwrap();
        let fixture = root.join("source");
        std::fs::write(&fixture, primary).unwrap();
        let stage = groups::audit_stage_image_fixture(&root, &recipe, &fixture).unwrap();
        std::fs::write(stage.join(recipe.filename(1).unwrap()), vae).unwrap();
        std::fs::write(stage.join(recipe.filename(2).unwrap()), b"wrong").unwrap();
        let downloads = Arc::new(Downloads::load(&root.join("data")).unwrap());
        let job = groups::register_with_queue(
            downloads.clone(),
            Client::new(),
            recipe.job(&root),
            recipe.group(),
            false,
            true,
        )
        .await
        .unwrap();
        let failure = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let job = downloads.jobs.lock().unwrap()[&job.id].clone();
                match job.status.as_str() {
                    // A visible terminal state precedes its final queue
                    // checkpoint. Production remove/retry waits for the worker
                    // registry too; teardown must observe the same boundary.
                    "failed" if !downloads.cancellations.lock().unwrap().contains_key(&job.id) => break job.error.unwrap(),
                    "completed" => panic!("the package was published despite a bad auxiliary"),
                    _ => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .unwrap();
        assert!(failure.contains("published SHA-256"), "{failure}");
        assert!(!Path::new(&job.destination).exists());
        assert!(installed(&root).is_empty());
        crate::downloads::remove(downloads.clone(), job.id.clone(), |_| {}).await.unwrap();
        assert!(!downloads.jobs.lock().unwrap().contains_key(&job.id));
        assert!(!stage.exists(), "The public remove action must clean the unpublished package");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    #[ignore = "live Hub and optional large image fixture, explicitly enabled for native audits"]
    async fn live_hub_image_options() {
        let client = Client::builder()
            .user_agent("hStudio-image-audit")
            .build()
            .unwrap();
        let repos = std::env::var("HSTUDIO_TEST_IMAGE_REPOS").unwrap();
        let fixture = std::env::var_os("HSTUDIO_TEST_IMAGE_FIXTURE").map(PathBuf::from);
        let mut fixture_exercised = false;
        for repo in repos.split(',') {
            let options = options(&client, repo).await.unwrap();
            assert!(!options.is_empty(), "no options for {repo}");
            for option in &options {
                eprintln!(
                    "{repo}: {} family={:?} bytes={} edit={} choices={} reason={:?}",
                    option.file,
                    option.family,
                    option.size_bytes,
                    option.supports_edit,
                    option.packages.len(),
                    option.reason
                );
                if option.reason.is_none() {
                    assert!(option.family.is_some() && option.complete_checkpoint.is_some());
                    for component in option.components.iter().chain(
                        option
                            .packages
                            .iter()
                            .flat_map(|package| &package.components),
                    ) {
                        assert!(
                            component
                                .tensor_data_bytes
                                .is_none_or(|bytes| bytes <= component.size_bytes)
                        );
                    }
                }
            }
            if let Some(source) = fixture.as_deref().filter(|_| !fixture_exercised) {
                if let Some(option) = options
                    .iter()
                    .find(|option| option.reason.is_none() && option.file.ends_with("Q4_0.gguf"))
                {
                    fixture_exercised = true;
                    let destination = std::env::temp_dir()
                        .join(format!("hstudio-image-audit-{}", uuid::Uuid::new_v4()));
                    let listing = hub_repository(&client, repo, Some(&option.revision))
                        .await
                        .unwrap();
                    let part = weight_files(&listing)
                        .unwrap()
                        .into_iter()
                        .find(|part| part.file == option.file)
                        .unwrap();
                    let Layout::Model(family, true) =
                        inspect(&client, repo, &option.revision, &part)
                            .await
                            .unwrap()
                            .layout
                    else {
                        panic!("expected a complete checkpoint")
                    };
                    let recipe = plans(
                        repo,
                        &option.revision,
                        license(&listing),
                        &part,
                        family,
                        true,
                        &[],
                    )
                    .unwrap()
                    .pop()
                    .unwrap();
                    assert_eq!(option.id, recipe.id());
                    groups::audit_stage_image_fixture(&destination, &recipe, source).unwrap();
                    let downloads = Arc::new(Downloads::load(&destination.join("data")).unwrap());
                    let start_fixture = |id: String| {
                        start(
                            downloads.clone(),
                            client.clone(),
                            destination.clone(),
                            repo.into(),
                            option.file.clone(),
                            option.revision.clone(),
                            id,
                        )
                    };
                    let rejected = start_fixture("0".repeat(64)).await.unwrap_err();
                    assert!(
                        rejected.contains("verified image package changed"),
                        "{rejected}"
                    );
                    let job = start_fixture(option.id.clone()).await.unwrap();
                    tokio::time::timeout(Duration::from_secs(120), async {
                        loop {
                            let job = downloads.jobs.lock().unwrap()[&job.id].clone();
                            match job.status.as_str() {
                                "completed" if !downloads.cancellations.lock().unwrap().contains_key(&job.id) => break,
                                "failed" => panic!("native image download failed: {:?}", job.error),
                                _ => tokio::time::sleep(Duration::from_millis(25)).await,
                            }
                        }
                    })
                    .await
                    .expect("native image download did not complete");
                    downloads.persist().unwrap();
                    let installed = installed(&destination);
                    assert_eq!(installed.len(), 1);
                    assert!(!installed[0].repair_needed);
                    let weights = resolve(&destination, &recipe.id()).unwrap().weights;
                    assert_eq!(std::fs::metadata(&weights).unwrap().len(), part.size_bytes);
                    let restored = Downloads::load(&destination.join("data")).unwrap();
                    assert!(
                        restored
                            .jobs
                            .lock()
                            .unwrap()
                            .values()
                            .all(|job| job.status == "completed")
                    );
                    remove_test_install(&restored, &destination, &recipe.id())
                        .await
                        .unwrap();
                    assert!(!weights.exists());
                    assert!(installed_recipe(&destination, &recipe.id()).is_none());
                    std::fs::remove_dir_all(destination).unwrap();
                }
            }
        }
        assert!(
            fixture.is_none() || fixture_exercised,
            "no usable option for the supplied Q4_0 fixture"
        );
    }
}

/// A portable verified-receipt fixture for filesystem integration tests.
/// It publishes the supplied bytes without starting an inference engine.
#[cfg(test)]
pub(crate) async fn test_image_install(root: &Path, fixture: &Path) -> String {
    let bytes = std::fs::read(fixture).unwrap();
    let recipe = Recipe {
        repo: "fixture/image".into(),
        revision: "a".repeat(40),
        family: Family::Sd1,
        license: String::new(),
        complete_checkpoint: true,
        components: vec![Component {
            kind: ComponentKind::Model,
            part: groups::Part {
                file: "image.safetensors".into(),
                size_bytes: bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(&bytes)),
            },
        }],
    };
    groups::audit_publish_image_fixture(root, &recipe, fixture).await.unwrap();
    recipe.id()
}
