//! Read only the GGUF header and useful scalar metadata; tensor data stays on disk.
use serde::Serialize;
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
            skip(f, 4)?;
            Ok(None)
        }
        7 => {
            skip(f, 1)?;
            Ok(None)
        }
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
            skip(f, 8)?;
            Ok(None)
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
    for _ in 0..n {
        let key = string(&mut f)?;
        let kind = u32le(&mut f)?;
        let wanted = matches!(
            key.as_str(),
            "general.name"
                | "general.architecture"
                | "general.file_type"
                | "general.parameter_count"
        ) || key.ends_with(".context_length");
        if let Some(v) = value(&mut f, kind, 0, wanted)? {
            if wanted {
                kv.insert(key, v);
            }
        }
    }
    let architecture = kv.get("general.architecture").cloned();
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
        context_length: architecture
            .as_ref()
            .and_then(|a| kv.get(&format!("{a}.context_length")))
            .and_then(|v| v.parse().ok()),
        parameter_count: kv
            .get("general.parameter_count")
            .and_then(|v| v.parse().ok()),
        architecture,
        file_type,
        quantization,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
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
