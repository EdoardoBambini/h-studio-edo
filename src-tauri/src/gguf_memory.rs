//! Encoded weight footprint from GGUF tensor descriptors, not file length.
//! GGML block widths/sizes match the pinned gguf-py GGML_QUANT_SIZES table.
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct TensorFootprint {
    pub total: u64,
    pub largest: u64,
    pub input: u64,
    pub input_embedding: u64,
    pub output: u64,
    pub output_projection: u64,
    pub other: u64,
    pub layers: BTreeMap<u64, u64>,
    pub layer_max: BTreeMap<u64, u64>,
    pub output_max: u64,
    pub complete: bool,
    pub has_output: bool,
}
impl TensorFootprint {
    pub fn new() -> Self {
        Self {
            complete: true,
            ..Self::default()
        }
    }
    pub fn observe(&mut self, name: &str, shape: &[u64], kind: u32) {
        let Some(bytes) = encoded_tensor_bytes(shape, kind) else {
            self.complete = false;
            return;
        };
        let Some(total) = self.total.checked_add(bytes) else {
            self.complete = false;
            return;
        };
        self.total = total;
        self.largest = self.largest.max(bytes);
        let slot = if let Some(index) = name
            .strip_prefix("blk.")
            .and_then(|rest| rest.split_once('.'))
            .and_then(|(index, _)| index.parse::<u64>().ok())
        {
            let maximum = self.layer_max.entry(index).or_default();
            *maximum = (*maximum).max(bytes);
            self.layers.entry(index).or_default()
        } else if name.starts_with("token_embd.")
            || name.starts_with("position_embd.")
            || name.starts_with("token_types.")
        {
            if name == "token_embd.weight" {
                self.input_embedding = self.input_embedding.saturating_add(bytes);
            }
            &mut self.input
        } else if name.starts_with("output.") || name.starts_with("output_norm.") {
            self.has_output |= name == "output.weight";
            self.output_max = self.output_max.max(bytes);
            if name == "output.weight" {
                self.output_projection = self.output_projection.saturating_add(bytes);
            }
            &mut self.output
        } else {
            &mut self.other
        };
        if let Some(value) = slot.checked_add(bytes) {
            *slot = value;
        } else {
            self.complete = false;
        }
    }
}

pub(super) fn encoded_tensor_bytes(shape: &[u64], kind: u32) -> Option<u64> {
    let (block, size) = block_size(kind)?;
    let (&row, rest) = shape.split_first().unwrap_or((&1, &[]));
    if row % block != 0 {
        return None;
    }
    let rows = rest
        .iter()
        .try_fold(1u64, |total, value| total.checked_mul(*value))?;
    (row / block).checked_mul(size)?.checked_mul(rows)
}

pub(super) fn tensor_shape_error(shape: &[u64], kind: u32) -> Option<&'static str> {
    let mut elements = 1i64;
    for dimension in shape {
        let Ok(dimension) = i64::try_from(*dimension) else {
            return Some("The GGUF tensor has a negative or unrepresentable dimension");
        };
        let Some(total) = elements.checked_mul(dimension) else {
            return Some("The GGUF tensor shape exceeds the runtime's supported element count");
        };
        elements = total;
    }
    // Unknown tensor formats retain unknown byte size, rather than inventing
    // a block geometry. Known formats follow gguf.cpp's encoded row check.
    if let Some((block, size)) = block_size(kind) {
        if shape.first().copied().unwrap_or(1) % block != 0 {
            return Some(
                "The GGUF tensor row size is incompatible with its quantization block size",
            );
        }
        if (elements as u64 / block).checked_mul(size).is_none() {
            return Some("The GGUF tensor byte size exceeds the runtime's supported range");
        }
    }
    None
}

fn block_size(kind: u32) -> Option<(u64, u64)> {
    Some(match kind {
        0 => (1, 4),
        1 | 30 => (1, 2),
        2 | 20 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        9 => (32, 36),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        15 => (256, 292),
        16 => (256, 66),
        17 => (256, 74),
        18 => (256, 98),
        19 => (256, 50),
        21 => (256, 110),
        22 => (256, 82),
        23 => (256, 136),
        24 => (1, 1),
        25 => (1, 2),
        26 => (1, 4),
        27 | 28 => (1, 8),
        29 => (256, 56),
        34 => (256, 54),
        35 => (256, 66),
        39 => (32, 17),
        40 => (64, 36),
        41 => (128, 18),
        42 => (64, 18),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_mixed_quantized_and_scalar_types_without_file_padding() {
        assert_eq!(encoded_tensor_bytes(&[256, 512], 12), Some(144 * 512));
        assert_eq!(encoded_tensor_bytes(&[256, 512], 0), Some(256 * 512 * 4));
        assert_eq!(encoded_tensor_bytes(&[256], 29), Some(56));
        assert_eq!(encoded_tensor_bytes(&[256], 34), Some(54));
        assert_eq!(encoded_tensor_bytes(&[256], 40), Some(144));
        assert_eq!(encoded_tensor_bytes(&[1536], 33), None);
        assert_eq!(encoded_tensor_bytes(&[257], 12), None);
        assert_eq!(encoded_tensor_bytes(&[u64::MAX, 2], 0), None);
    }
    #[test]
    fn records_unequal_layers_and_a_tied_output_embedding() {
        let mut weights = TensorFootprint::new();
        weights.observe("token_embd.weight", &[32, 64], 2);
        weights.observe("blk.0.ffn_down.weight", &[32, 64], 2);
        weights.observe("blk.1.ffn_down.weight", &[32, 128], 2);
        weights.observe("output_norm.weight", &[32], 0);
        assert!(weights.complete);
        assert!(!weights.has_output);
        assert_eq!(weights.layers.get(&0), Some(&1152));
        assert_eq!(weights.layers.get(&1), Some(&2304));
        assert_eq!(weights.input_embedding, 1152);
        assert_eq!(weights.output, 128);
        assert_eq!(weights.total, 4736);
        assert_eq!(weights.largest, 2304);
    }
    #[test]
    fn validates_native_signed_geometry_without_rejecting_zero_element_tensors() {
        assert_eq!(
            tensor_shape_error(&[u64::MAX], 0),
            Some("The GGUF tensor has a negative or unrepresentable dimension")
        );
        assert!(tensor_shape_error(&[i64::MAX as u64, 2], 0)
            .unwrap()
            .contains("element count"));
        assert!(tensor_shape_error(&[i64::MAX as u64], 28)
            .unwrap()
            .contains("byte size"));
        assert!(tensor_shape_error(&[31, 2], 2)
            .unwrap()
            .contains("block size"));
        assert_eq!(tensor_shape_error(&[0, 2], 0), None);
        assert_eq!(encoded_tensor_bytes(&[0, 2], 0), Some(0));
        assert_eq!(encoded_tensor_bytes(&[], 0), Some(4));
        assert_eq!(tensor_shape_error(&[31, 2], 1000), None);
    }
}
