//! Read only the GGUF header and useful scalar metadata; tensor data stays on disk.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(skip)]
    pub header_bytes: u64,
    pub name: Option<String>,
    pub architecture: Option<String>,
    pub context_length: Option<u64>,
    pub parameter_count: Option<u64>,
    pub file_type: Option<u64>,
    pub quantization: Option<String>,
    pub model_defaults: ModelDefaults,
    pub capabilities: ModelCapabilities,
    pub memory_metadata: MemoryMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDefaults {
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u64>,
    pub min_p: Option<f64>,
    pub repeat_penalty: Option<f64>,
    pub source: String,
}
impl Default for ModelDefaults {
    fn default() -> Self {
        Self {
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            repeat_penalty: None,
            source: "unavailable".into(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct ModelCapabilities {
    pub reasoning: Option<bool>,
    pub thinking_toggle: Option<bool>,
    pub reasoning_effort: Option<bool>,
    pub reasoning_effort_levels: Option<Vec<String>>,
    pub reasoning_effort_default: Option<String>,
    pub tool_calls: Option<bool>,
    pub source: String,
}
impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            reasoning: None,
            thinking_toggle: None,
            reasoning_effort: None,
            reasoning_effort_levels: None,
            reasoning_effort_default: None,
            tool_calls: None,
            source: "unavailable".into(),
        }
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct MemoryMetadata {
    pub architecture: Option<String>,
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub attention_head_count: Option<u64>,
    pub attention_head_count_kv: Option<u64>,
    pub attention_key_length: Option<u64>,
    pub attention_value_length: Option<u64>,
    pub context_length: Option<u64>,
    pub tensor_data_bytes: Option<u64>,
    pub sliding_window: Option<u64>,
    pub recurrent_layers: Option<Vec<bool>>,
    pub full_attention_interval: Option<u64>,
    pub nextn_predict_layers: Option<u64>,
    pub ssm_conv_kernel: Option<u64>,
    pub ssm_inner_size: Option<u64>,
    pub ssm_state_size: Option<u64>,
    pub ssm_group_count: Option<u64>,
    pub has_recurrent_state: bool,
    pub has_per_layer_attention: bool,
}

const MAX_HEADER_BYTES: u64 = 32 * 1024 * 1024;
const MAX_METADATA_ITEMS: u64 = 1_000_000;
struct HeaderReader {
    file: File,
    size: u64,
    position: u64,
    items: u64,
}
impl HeaderReader {
    fn read_exact(&mut self, buffer: &mut [u8]) -> std::io::Result<()> {
        if self.position.saturating_add(buffer.len() as u64) > MAX_HEADER_BYTES {
            return Err(std::io::Error::other(
                "GGUF header exceeds the 32 MiB scan budget",
            ));
        }
        self.file.read_exact(buffer)?;
        self.position += buffer.len() as u64;
        Ok(())
    }
    fn add_items(&mut self, n: u64) -> Result<(), String> {
        self.items = self
            .items
            .checked_add(n)
            .ok_or("GGUF metadata item overflow")?;
        if self.items > MAX_METADATA_ITEMS {
            return Err("GGUF metadata exceeds the aggregate scan budget".into());
        }
        Ok(())
    }
}
fn bytes<const N: usize>(f: &mut HeaderReader) -> Result<[u8; N], String> {
    let mut b = [0; N];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}
fn u32le(f: &mut HeaderReader) -> Result<u32, String> {
    Ok(u32::from_le_bytes(bytes(f)?))
}
fn u64le(f: &mut HeaderReader) -> Result<u64, String> {
    Ok(u64::from_le_bytes(bytes(f)?))
}
fn string(f: &mut HeaderReader) -> Result<String, String> {
    let n = u64le(f)?;
    if n > 1_048_576 {
        return Err("GGUF string is too large".into());
    }
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    String::from_utf8(b).map_err(|_| "Invalid UTF-8 in GGUF header".into())
}
fn skip(f: &mut HeaderReader, n: u64) -> Result<(), String> {
    let pos = f.position;
    let end = pos.checked_add(n).ok_or("GGUF header overflow")?;
    if end > f.size {
        return Err("Truncated GGUF header".into());
    }
    if end > MAX_HEADER_BYTES {
        return Err("GGUF header exceeds the 32 MiB scan budget".into());
    }
    f.file
        .seek(SeekFrom::Start(end))
        .map_err(|e| e.to_string())?;
    f.position = end;
    Ok(())
}
fn value(
    f: &mut HeaderReader,
    kind: u32,
    depth: u8,
    capture: bool,
) -> Result<Option<String>, String> {
    if depth > 2 {
        return Err("Nested GGUF metadata is too deep".into());
    }
    match kind {
        0 => Ok(Some(bytes::<1>(f)?[0].to_string())),
        1 => Ok(Some((bytes::<1>(f)?[0] as i8).to_string())),
        2 => Ok(Some(u16::from_le_bytes(bytes(f)?).to_string())),
        3 => Ok(Some(i16::from_le_bytes(bytes(f)?).to_string())),
        4 => Ok(Some(u32le(f)?.to_string())),
        5 => Ok(Some(i32::from_le_bytes(bytes(f)?).to_string())),
        6 => {
            let value = f32::from_le_bytes(bytes(f)?);
            Ok((capture && value.is_finite()).then(|| value.to_string()))
        }
        7 => Ok(Some((bytes::<1>(f)?[0] != 0).to_string())),
        8 => {
            if capture {
                Ok(Some(string(f)?))
            } else {
                let n = u64le(f)?;
                skip(f, n)?;
                Ok(None)
            }
        }
        9 => {
            let item = u32le(f)?;
            let n = u64le(f)?;
            f.add_items(n)?;
            if n > MAX_METADATA_ITEMS {
                return Err("GGUF metadata array is too large".into());
            }
            let width = match item {
                0 | 1 | 7 => Some(1),
                2 | 3 => Some(2),
                4..=6 => Some(4),
                10..=12 => Some(8),
                _ => None,
            };
            if capture && depth == 0 && n <= 4096 && matches!(item, 4 | 7) {
                let mut values = Vec::new();
                for _ in 0..n {
                    values.push(value(f, item, depth + 1, true)?.unwrap_or_default());
                }
                return Ok(Some(format!("[{}]", values.join(","))));
            }
            if let Some(w) = width {
                skip(f, n.checked_mul(w).ok_or("GGUF array overflow")?)?;
            } else {
                for _ in 0..n {
                    value(f, item, depth + 1, false)?;
                }
            }
            Ok(None)
        }
        10 => Ok(Some(u64le(f)?.to_string())),
        11 => Ok(Some(i64::from_le_bytes(bytes(f)?).to_string())),
        12 => {
            let value = f64::from_le_bytes(bytes(f)?);
            Ok((capture && value.is_finite()).then(|| value.to_string()))
        }
        _ => Err(format!("Unsupported GGUF metadata type {kind}")),
    }
}

pub fn read(path: &Path) -> Result<Metadata, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut f = HeaderReader {
        file,
        size,
        position: 0,
        items: 0,
    };
    if bytes::<4>(&mut f)? != *b"GGUF" {
        return Err("File has no GGUF header".into());
    }
    let version = u32le(&mut f)?;
    if !(2..=3).contains(&version) {
        return Err(format!("Unsupported GGUF version {version}"));
    }
    let _tensors = u64le(&mut f)?;
    let n = u64le(&mut f)?;
    if n > 100_000 {
        return Err("GGUF metadata count is too large".into());
    }
    f.add_items(n)?;
    let mut kv = HashMap::new();
    let mut per_layer = false;
    let mut recurrent = false;
    for _ in 0..n {
        let key = string(&mut f)?;
        let kind = u32le(&mut f)?;
        let wanted = matches!(
            key.as_str(),
            "general.name"
                | "general.architecture"
                | "general.file_type"
                | "general.parameter_count"
                | "general.sampling.temp"
                | "general.sampling.top_p"
                | "general.sampling.top_k"
                | "general.sampling.min_p"
                | "general.sampling.penalty_repeat"
                | "tokenizer.chat_template"
        ) || [
            ".context_length",
            ".block_count",
            ".embedding_length",
            ".attention.head_count",
            ".attention.head_count_kv",
            ".attention.key_length",
            ".attention.value_length",
            ".attention.sliding_window",
            ".attention.recurrent_layers",
            ".full_attention_interval",
            ".nextn_predict_layers",
            ".ssm.conv_kernel",
            ".ssm.inner_size",
            ".ssm.state_size",
            ".ssm.group_count",
        ]
        .iter()
        .any(|suffix| key.ends_with(suffix));
        per_layer |=
            kind == 9 && key.contains(".attention.") && !key.ends_with(".recurrent_layers");
        recurrent |= key.contains(".ssm.") || key.contains(".recurrent.");
        if let Some(v) = value(&mut f, kind, 0, wanted)? {
            if wanted {
                kv.insert(key, v);
            }
        }
    }
    let architecture = kv.get("general.architecture").cloned();
    let architecture_number = |suffix: &str| {
        architecture
            .as_ref()
            .and_then(|a| kv.get(&format!("{a}.{suffix}")))
            .and_then(|v| v.parse::<u64>().ok())
    };
    // The runtime parses --ctx-size as a signed 32-bit integer. Do not publish
    // zero or an unusable metadata value as a client's supported token budget.
    let context_length = architecture_number("context_length")
        .filter(|value| *value > 0 && *value <= i32::MAX as u64);
    let memory_metadata = MemoryMetadata {
        architecture: architecture.clone(),
        block_count: architecture_number("block_count"),
        embedding_length: architecture_number("embedding_length"),
        attention_head_count: architecture_number("attention.head_count"),
        attention_head_count_kv: architecture_number("attention.head_count_kv"),
        attention_key_length: architecture_number("attention.key_length"),
        attention_value_length: architecture_number("attention.value_length"),
        context_length,
        sliding_window: architecture_number("attention.sliding_window"),
        recurrent_layers: architecture
            .as_ref()
            .and_then(|a| kv.get(&format!("{a}.attention.recurrent_layers")))
            .and_then(|v| serde_json::from_str(v).ok()),
        full_attention_interval: architecture_number("full_attention_interval"),
        nextn_predict_layers: architecture_number("nextn_predict_layers"),
        ssm_conv_kernel: architecture_number("ssm.conv_kernel"),
        ssm_inner_size: architecture_number("ssm.inner_size"),
        ssm_state_size: architecture_number("ssm.state_size"),
        ssm_group_count: architecture_number("ssm.group_count"),
        has_recurrent_state: recurrent,
        has_per_layer_attention: per_layer,
        tensor_data_bytes: None,
    };
    let number = |key: &str, low: f64, high: f64| {
        kv.get(key)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= low && *v <= high)
    };
    let mut model_defaults = ModelDefaults {
        temperature: number("general.sampling.temp", 0.0, 10.0),
        top_p: number("general.sampling.top_p", 0.0, 1.0),
        top_k: kv
            .get("general.sampling.top_k")
            .and_then(|v| v.parse::<u32>().ok())
            .map(u64::from),
        min_p: number("general.sampling.min_p", 0.0, 1.0),
        repeat_penalty: number("general.sampling.penalty_repeat", 0.0, 10.0),
        ..ModelDefaults::default()
    };
    if model_defaults.temperature.is_some()
        || model_defaults.top_p.is_some()
        || model_defaults.top_k.is_some()
        || model_defaults.min_p.is_some()
        || model_defaults.repeat_penalty.is_some()
    {
        model_defaults.source = "gguf".into();
    }
    let capabilities = kv
        .get("tokenizer.chat_template")
        .map(|template| crate::template::capabilities(template))
        .unwrap_or_default();
    let file_type = kv.get("general.file_type").and_then(|v| v.parse().ok());
    let quantization = file_type
        .and_then(|v| match v {
            0 => Some("F32"),
            1 => Some("F16"),
            2 => Some("Q4_0"),
            3 => Some("Q4_1"),
            7 => Some("Q8_0"),
            8 => Some("Q5_0"),
            9 => Some("Q5_1"),
            10 => Some("Q2_K"),
            11 => Some("Q3_K_S"),
            12 => Some("Q3_K_M"),
            13 => Some("Q3_K_L"),
            14 => Some("Q4_K_S"),
            15 => Some("Q4_K_M"),
            16 => Some("Q5_K_S"),
            17 => Some("Q5_K_M"),
            18 => Some("Q6_K"),
            32 => Some("BF16"),
            _ => None,
        })
        .map(str::to_string);
    Ok(Metadata {
        header_bytes: f.position,
        name: kv.get("general.name").cloned(),
        context_length,
        parameter_count: kv
            .get("general.parameter_count")
            .and_then(|v| v.parse().ok()),
        architecture,
        file_type,
        quantization,
        model_defaults,
        capabilities,
        memory_metadata,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn fixture(entries: Vec<(&str, u32, Vec<u8>)>) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("llama-deck-metadata-{}", uuid::Uuid::new_v4()));
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend((entries.len() as u64).to_le_bytes());
        for (key, kind, value) in entries {
            bytes.extend((key.len() as u64).to_le_bytes());
            bytes.extend(key.as_bytes());
            bytes.extend(kind.to_le_bytes());
            bytes.extend(value);
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
    fn text(value: &str) -> Vec<u8> {
        let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
        bytes.extend(value.as_bytes());
        bytes
    }
    #[test]
    fn reads_hybrid_boolean_layer_mask_and_state_dimensions() {
        let mut mask = 7u32.to_le_bytes().to_vec();
        mask.extend(4u64.to_le_bytes());
        mask.extend([1, 1, 1, 0]);
        let path = fixture(vec![
            ("general.architecture", 8, text("qwen35")),
            ("qwen35.attention.recurrent_layers", 9, mask),
            ("qwen35.ssm.state_size", 4, 128u32.to_le_bytes().to_vec()),
            (
                "qwen35.nextn_predict_layers",
                4,
                1u32.to_le_bytes().to_vec(),
            ),
        ]);
        let m = read(&path).unwrap().memory_metadata;
        assert_eq!(m.recurrent_layers, Some(vec![true, true, true, false]));
        assert_eq!(m.ssm_state_size, Some(128));
        assert_eq!(m.nextn_predict_layers, Some(1));
        assert!(!m.has_per_layer_attention);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "requires a user-supplied bounded real Qwen3.8 GGUF header prefix"]
    fn actual_qwen_header_has_effort_domain_and_hybrid_metadata() {
        let path = std::env::var("LLAMA_DECK_METADATA_FIXTURE").unwrap();
        let m = read(Path::new(&path)).unwrap();
        assert_eq!(
            m.capabilities.reasoning_effort_levels,
            Some(vec!["low".into(), "medium".into(), "xhigh".into()])
        );
        assert_eq!(
            m.capabilities.reasoning_effort_default.as_deref(),
            Some("xhigh")
        );
        assert_eq!(m.capabilities.tool_calls, Some(true));
        assert_eq!(
            m.memory_metadata
                .recurrent_layers
                .as_ref()
                .unwrap()
                .iter()
                .filter(|v| **v)
                .count(),
            48
        );
        assert_eq!(m.memory_metadata.ssm_state_size, Some(128));
        assert!(!m.memory_metadata.has_per_layer_attention);
        println!("{}", serde_json::to_string(&m).unwrap());
    }
    #[test]
    fn invalid_declared_context_remains_unknown() {
        for context in [0u64, i32::MAX as u64 + 1, u64::MAX] {
            let path = fixture(vec![
                ("general.architecture", 8, text("llama")),
                ("llama.context_length", 10, context.to_le_bytes().to_vec()),
            ]);
            let metadata = read(&path).unwrap();
            assert_eq!(metadata.context_length, None);
            assert_eq!(metadata.memory_metadata.context_length, None);
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn metadata_defaults_and_capabilities_come_from_the_file() {
        let path = fixture(vec![
            ("general.architecture", 8, text("llama")),
            ("llama.context_length", 4, 131072u32.to_le_bytes().to_vec()),
            ("llama.block_count", 4, 32u32.to_le_bytes().to_vec()),
            ("llama.embedding_length", 4, 4096u32.to_le_bytes().to_vec()),
            (
                "llama.attention.head_count",
                4,
                32u32.to_le_bytes().to_vec(),
            ),
            (
                "llama.attention.head_count_kv",
                4,
                8u32.to_le_bytes().to_vec(),
            ),
            ("general.sampling.temp", 6, 0.65f32.to_le_bytes().to_vec()),
            ("general.sampling.top_p", 12, 0.92f64.to_le_bytes().to_vec()),
            ("general.sampling.top_k", 4, 30u32.to_le_bytes().to_vec()),
            (
                "general.sampling.penalty_repeat",
                6,
                1.05f32.to_le_bytes().to_vec(),
            ),
            (
                "tokenizer.chat_template",
                8,
                text("{% if enable_thinking %}<think>{{ reasoning_effort }}{% endif %}"),
            ),
        ]);
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.context_length, Some(131072));
        assert_eq!(metadata.model_defaults.source, "gguf");
        assert!((metadata.model_defaults.temperature.unwrap() - 0.65).abs() < 0.00001);
        assert_eq!(metadata.model_defaults.top_p, Some(0.92));
        assert_eq!(metadata.model_defaults.top_k, Some(30));
        assert_eq!(metadata.capabilities.reasoning, Some(true));
        assert_eq!(metadata.capabilities.thinking_toggle, Some(true));
        assert_eq!(metadata.capabilities.reasoning_effort, Some(true));
        assert_eq!(metadata.memory_metadata.block_count, Some(32));
        assert_eq!(metadata.memory_metadata.attention_head_count_kv, Some(8));
        assert_eq!(metadata.memory_metadata.tensor_data_bytes, None);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn absent_defaults_remain_unknown_and_complex_attention_is_marked() {
        let path = fixture(vec![]);
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.model_defaults.source, "unavailable");
        assert_eq!(metadata.model_defaults.temperature, None);
        assert_eq!(metadata.context_length, None);
        assert_eq!(metadata.capabilities.reasoning, None);
        std::fs::remove_file(path).unwrap();
        let mut array = 4u32.to_le_bytes().to_vec();
        array.extend(2u64.to_le_bytes());
        array.extend([0u8; 8]);
        let path = fixture(vec![
            ("hybrid.attention.head_count_kv", 9, array),
            ("hybrid.ssm.state_size", 4, 128u32.to_le_bytes().to_vec()),
            ("general.sampling.temp", 6, f32::NAN.to_le_bytes().to_vec()),
        ]);
        let metadata = read(&path).unwrap();
        assert!(metadata.memory_metadata.has_per_layer_attention);
        assert!(metadata.memory_metadata.has_recurrent_state);
        assert_eq!(metadata.model_defaults.temperature, None);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn rejects_corrupted_header_without_allocating_unbounded_memory() {
        let path = std::env::temp_dir().join(format!("llama-deck-gguf-{}", std::process::id()));
        let mut f = File::create(&path).unwrap();
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        f.write_all(&1u64.to_le_bytes()).unwrap();
        f.write_all(&u64::MAX.to_le_bytes()).unwrap();
        drop(f);
        assert!(read(&path).unwrap_err().contains("too large"));
        std::fs::remove_file(path).unwrap();
    }
}
