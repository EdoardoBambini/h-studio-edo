import type { ModelMemoryMetadata } from "./types";

export type CacheType =
  | "f32"
  | "f16"
  | "bf16"
  | "q8_0"
  | "q4_0"
  | "q4_1"
  | "q5_0"
  | "q5_1"
  | "iq4_nl";
export interface MemoryOptions {
  backend?: "cpu" | "metal" | "cuda" | "vulkan" | "unknown";
  flashAttention?: "on" | "off" | "auto";
  batchSize?: number;
  microBatchSize?: number;
  cacheTypeK?: CacheType;
  cacheTypeV?: CacheType;
  swaFull?: boolean;
  kvOffload?: boolean;
  unifiedMemory?: boolean;
  useMmap?: boolean;
  mtpEnabled?: boolean;
  embeddedMtp?: boolean;
  lora?: boolean;
  draft?: {
    metadata: ModelMemoryMetadata | null;
    contextTokens?: number;
    gpuLayers?: string;
    mode?: string;
    backend?: MemoryOptions["backend"];
    kvOffload?: boolean;
  } | null;
  projector?: { metadata: ModelMemoryMetadata | null } | null;
}
export interface CacheEstimate {
  bytes: number | null;
  reason: string;
  paddedTokens: number | null;
  layerBytes: number[] | null;
  layerAllocationBytes: number[] | null;
  largestAllocationBytes: number | null;
  stateBytes: number | null;
}
export const positive = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value > 0;
const nonnegative = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const padded = (value: number) => Math.ceil(value / 256) * 256;
const uniform = new Set([
  "llama",
  "mistral",
  "qwen2",
  "qwen2moe",
  "qwen3",
  "qwen3moe",
  "phi2",
  "phi3",
  "starcoder2",
  "stablelm",
  "gpt2",
  "gptneox",
  "olmo",
  "olmo2",
  "gemma",
  "gemma2",
  "gemma3",
  "gemma3n",
  "gemma4",
  "cohere2",
  "cohere2moe",
  "granite_swa",
]);
const hybrid = new Set(["qwen35", "qwen35moe"]);
const swaArchitectures = new Set([
  "gemma2",
  "gemma3",
  "gemma3n",
  "gemma4",
  "cohere2",
  "cohere2moe",
  "olmo2",
  "granite_swa",
]);
const mlaArchitectures = new Set(["deepseek2", "deepseek2ocr", "deepseek32"]);
const rowFormats: Record<CacheType, [number, number]> = {
  f32: [1, 4],
  f16: [1, 2],
  bf16: [1, 2],
  q8_0: [32, 34],
  q4_0: [32, 18],
  q4_1: [32, 20],
  q5_0: [32, 22],
  q5_1: [32, 24],
  iq4_nl: [32, 18],
};
export function cacheRowBytes(
  elements: number,
  type: CacheType,
): number | null {
  const format = rowFormats[type];
  if (!format || !nonnegative(elements) || elements % format[0]) return null;
  const bytes = (elements / format[0]) * format[1];
  return nonnegative(bytes) ? bytes : null;
}
function recurrentMask(
  m: ModelMemoryMetadata,
  layers: number,
): boolean[] | null {
  if (!hybrid.has(m.architecture || "")) return Array(layers).fill(false);
  if (m.recurrentLayers != null) {
    if (
      m.recurrentLayers.length !== m.blockCount ||
      m.recurrentLayers.some((x) => typeof x !== "boolean")
    )
      return null;
    return m.recurrentLayers.slice(0, layers);
  }
  const interval = m.fullAttentionInterval ?? 4;
  if (!positive(interval)) return null;
  return Array.from(
    { length: layers },
    (_, index) => (index + 1) % interval !== 0,
  );
}
export function hybridState(
  m: ModelMemoryMetadata,
  layers: number,
): { mask: boolean[]; bytes: number; layerBytes: number[] } | null {
  if (!nonnegative(layers) || layers > 100_000) return null;
  const mask = recurrentMask(m, layers);
  if (!mask) return null;
  if (!mask.some(Boolean))
    return { mask, bytes: 0, layerBytes: Array(layers).fill(0) };
  if (!hybrid.has(m.architecture || "")) return null;
  const conv = m.ssmConvKernel,
    inner = m.ssmInnerSize,
    state = m.ssmStateSize,
    groups = m.ssmGroupCount;
  if (![conv, inner, state, groups].every(positive)) return null;
  const each =
    4 * ((conv! - 1) * (inner! + 2 * groups! * state!) + state! * inner!);
  const bytes = mask.filter(Boolean).length * each;
  if (!nonnegative(bytes)) return null;
  return {
    mask,
    bytes,
    layerBytes: mask.map((recurrent) => (recurrent ? each : 0)),
  };
}
function slidingWindow(m: ModelMemoryMetadata): number | null {
  // Gemma2's native loader supplies this default even in older GGUF files.
  return m.slidingWindow ?? (m.architecture === "gemma2" ? 4096 : null);
}
function swaMask(m: ModelMemoryMetadata, layers: number): boolean[] | null {
  if (!positive(slidingWindow(m))) return Array(layers).fill(false);
  if (!swaArchitectures.has(m.architecture || "")) return null;
  if (m.slidingWindowPattern != null) {
    if (
      m.slidingWindowPattern.length !== m.blockCount ||
      m.slidingWindowPattern.some((x) => typeof x !== "boolean")
    )
      return null;
    return m.slidingWindowPattern.slice(0, layers);
  }
  const defaults: Record<string, number> = {
    gemma2: 2,
    gemma3: 6,
    gemma3n: 5,
    cohere2: 4,
    cohere2moe: 4,
    olmo2: 4,
  };
  const interval = m.slidingWindowInterval ?? defaults[m.architecture || ""];
  if (!nonnegative(interval)) return null;
  // Cohere2MoE alone starts each interval with a dense layer.
  return Array.from(
    { length: layers },
    (_, index) =>
      interval === 0 ||
      (m.architecture === "cohere2moe"
        ? index % interval !== 0
        : index % interval < interval - 1),
  );
}
function perLayer(
  array: number[] | null | undefined,
  scalar: number | null | undefined,
  index: number,
  total: number,
): number | null {
  if (array != null) {
    if (array.length !== total || array.some((value) => !nonnegative(value)))
      return null;
    return array[index];
  }
  return nonnegative(scalar) ? scalar : null;
}
/** Mirrors pinned llama-context, llama-kv-cache/iswwa and model memory filters.
 * Includes encoded cache tensors, not backend allocation overhead. */
export function estimateCache(
  m: ModelMemoryMetadata | null,
  context: number,
  options: MemoryOptions = {},
): CacheEstimate {
  const fail = (reason: string, pad: number | null = null): CacheEstimate => ({
    bytes: null,
    reason,
    paddedTokens: pad,
    layerBytes: null,
    layerAllocationBytes: null,
    largestAllocationBytes: null,
    stateBytes: null,
  });
  if (!positive(context) || context > 2147483647)
    return fail("A valid context allocation is needed to estimate KV memory.");
  const tokens = padded(context);
  if (!m)
    return fail(
      "Inspect the GGUF header to read layer and attention dimensions; KV-cache memory is unknown.",
      tokens,
    );
  const architecture = m.architecture || "",
    total = m.blockCount,
    next = m.nextnPredictLayers ?? 0;
  if (
    !positive(total) ||
    total > 100_000 ||
    !nonnegative(next) ||
    next >= total
  )
    return fail(
      "Layer count or MTP layer metadata is missing or inconsistent.",
      tokens,
    );
  const layers = total - next;
  const isMla =
    mlaArchitectures.has(architecture) &&
    positive(m.attentionKeyLengthMla) &&
    positive(m.attentionValueLengthMla) &&
    positive(m.attentionKvLoraRank);
  if (
    (!uniform.has(architecture) && !hybrid.has(architecture) && !isMla) ||
    (m.hasRecurrentState && !hybrid.has(architecture))
  )
    return fail(
      `The ${architecture || "unknown"} architecture has an unsupported runtime memory layout.`,
      tokens,
    );
  if (m.attentionKeyLengths != null || m.attentionValueLengths != null)
    return fail(
      "The pinned runtime requires scalar K/V head lengths; these per-layer key/value arrays cannot be estimated as a supported layout.",
      tokens,
    );
  if (
    m.hasPerLayerAttention &&
    !m.attentionHeadCounts &&
    !m.attentionHeadCountsKv &&
    !m.slidingWindowPattern
  )
    return fail(
      "Unrecognized per-layer attention metadata prevents a reliable cache estimate.",
      tokens,
    );
  const state = hybridState(m, layers);
  if (!state)
    return fail(
      "The hybrid attention mask or recurrent-state dimensions are missing or inconsistent.",
      tokens,
    );
  const sliding = swaMask(m, layers);
  if (!sliding)
    return fail(
      "Sliding-window layout is missing or not supported for this architecture.",
      tokens,
    );
  const rows: {
    key: number;
    value: number;
    heads: number;
    tokens: number;
    skip: boolean;
  }[] = [];
  const sharedStart =
    architecture === "gemma3n"
      ? 20
      : architecture === "gemma4"
        ? total - (m.attentionSharedKvLayers ?? 0)
        : layers;
  if (!nonnegative(sharedStart) || sharedStart > total)
    return fail("Shared KV layer metadata is inconsistent.", tokens);
  const ubatch = options.microBatchSize ?? 256;
  if (!positive(ubatch))
    return fail("A valid micro-batch size is required.", tokens);
  for (let index = 0; index < layers; index++) {
    const heads = perLayer(
        m.attentionHeadCounts,
        m.attentionHeadCount,
        index,
        total,
      ),
      kv = perLayer(
        m.attentionHeadCountsKv,
        m.attentionHeadCountKv ?? heads,
        index,
        total,
      );
    if (
      state.mask[index] ||
      index >= sharedStart ||
      ((heads === 0 || kv === 0) &&
        (m.attentionHeadCounts != null || m.attentionHeadCountsKv != null))
    ) {
      rows.push({ key: 0, value: 0, heads: 0, tokens, skip: true });
      continue;
    }
    if (!positive(heads) || !positive(kv) || kv > heads || heads % kv)
      return fail(
        "Layer count or attention / KV head dimensions are missing or inconsistent.",
        tokens,
      );
    const derived =
      positive(m.embeddingLength) && m.embeddingLength % heads === 0
        ? m.embeddingLength / heads
        : null;
    const key = sliding[index]
      ? (m.attentionKeyLengthSwa ??
        perLayer(
          m.attentionKeyLengths,
          m.attentionKeyLength ?? derived,
          index,
          total,
        ))
      : perLayer(
          m.attentionKeyLengths,
          m.attentionKeyLength ?? derived,
          index,
          total,
        );
    const value = sliding[index]
      ? (m.attentionValueLengthSwa ??
        perLayer(
          m.attentionValueLengths,
          m.attentionValueLength ?? derived,
          index,
          total,
        ))
      : perLayer(
          m.attentionValueLengths,
          m.attentionValueLength ?? derived,
          index,
          total,
        );
    if (!positive(key) || !positive(value))
      return fail(
        "Key/value head dimensions cannot be determined from this GGUF header.",
        tokens,
      );
    if (
      isMla &&
      (kv !== 1 ||
        key !==
          m.attentionKvLoraRank! +
            (m.ropeDimensionCount ?? key - m.attentionKvLoraRank!))
    )
      return fail(
        "The MLA cache dimensions are incomplete or inconsistent.",
        tokens,
      );
    const cells =
      sliding[index] && !options.swaFull
        ? padded(Math.min(tokens, slidingWindow(m)! + ubatch))
        : tokens;
    rows.push({
      key: key * kv,
      value: isMla ? 0 : value * kv,
      heads,
      tokens: cells,
      skip: false,
    });
  }
  const k = options.cacheTypeK ?? "f16",
    v = options.cacheTypeV ?? "f16";
  if (
    v !== "f16" &&
    v !== "bf16" &&
    v !== "f32" &&
    options.flashAttention !== "on"
  )
    return fail(
      "Quantized V cache requires confirmed Flash Attention in the pinned runtime.",
      tokens,
    );
  let maxV = Math.max(0, ...rows.map((row) => row.value));
  if (
    options.flashAttention !== "on" &&
    rows.some((row) => !row.skip) &&
    !isMla
  ) {
    // Native hparams computes this over *all* declared layers, including
    // shared/filtered/MTP layers whose own cache may not be allocated.
    const allSliding = swaMask(m, total);
    if (!allSliding)
      return fail("The maximum V-cache width is unknown.", tokens);
    for (let index = 0; index < total; index++) {
      const heads = perLayer(
        m.attentionHeadCounts,
        m.attentionHeadCount,
        index,
        total,
      );
      const headsKv = perLayer(
        m.attentionHeadCountsKv,
        m.attentionHeadCountKv ?? heads,
        index,
        total,
      );
      if (headsKv === 0) continue;
      const derived =
        positive(heads) &&
        positive(m.embeddingLength) &&
        m.embeddingLength % heads === 0
          ? m.embeddingLength / heads
          : null;
      const value = allSliding[index]
        ? (m.attentionValueLengthSwa ?? m.attentionValueLength ?? derived)
        : (m.attentionValueLength ?? derived);
      if (!positive(value) || !positive(headsKv) || !positive(value * headsKv))
        return fail("The maximum V-cache width is unknown.", tokens);
      maxV = Math.max(maxV, value * headsKv);
    }
  }
  let largest = 0;
  const layerBytes: number[] = [];
  const layerAllocationBytes: number[] = [];
  for (const row of rows) {
    if (row.skip) {
      layerBytes.push(0);
      layerAllocationBytes.push(0);
      continue;
    }
    const key = cacheRowBytes(row.key, k),
      value = cacheRowBytes(
        options.flashAttention === "on" ? row.value : maxV,
        v,
      );
    if (key === null || value === null)
      return fail(
        "The selected cache quantization cannot encode these row dimensions.",
        tokens,
      );
    const kBytes = key * row.tokens,
      vBytes = value * row.tokens;
    if (!nonnegative(kBytes) || !nonnegative(vBytes))
      return fail(
        "The KV-cache calculation exceeds the supported numeric range.",
        tokens,
      );
    largest = Math.max(largest, kBytes, vBytes);
    layerBytes.push(kBytes + vBytes);
    layerAllocationBytes.push(Math.max(kBytes, vBytes));
  }
  const bytes = layerBytes.reduce((a, b) => a + b, 0);
  if (!nonnegative(bytes))
    return fail(
      "The KV-cache calculation exceeds the supported numeric range.",
      tokens,
    );
  return {
    bytes,
    reason: `${layers} model layers; ${tokens.toLocaleString("en-US")} cache tokens; ${k} K / ${v} V${sliding.some(Boolean) ? `; sliding cache ${options.swaFull ? "full context" : "window + micro-batch"}` : ""}${isMla ? "; compressed MLA K-only cache" : ""}${options.flashAttention !== "on" && new Set(rows.map((row) => row.value)).size > 1 ? "; conservative V padding without confirmed Flash Attention" : ""}.`,
    paddedTokens: tokens,
    layerBytes,
    layerAllocationBytes,
    largestAllocationBytes: largest,
    stateBytes: state.bytes,
  };
}

export interface WeightPlacement {
  cpuBytes: number;
  gpuBytes: number;
  sharedAliasBytes: number;
  gpuLayerIndices: number[];
  largestTensorBytes: number | null;
  reason: string;
}
export function weightPlacement(
  m: ModelMemoryMetadata | null,
  gpuLayers: string,
  options: MemoryOptions = {},
): WeightPlacement | null {
  if (
    !m?.tensorFootprintComplete ||
    !positive(m.tensorDataBytes) ||
    !m.tensorLayerBytes ||
    !positive(m.blockCount) ||
    m.blockCount > 100_000 ||
    m.tensorLayerBytes.length !== m.blockCount
  )
    return null;
  if (
    m.tensorLayerBytes.some((value) => !nonnegative(value)) ||
    ![m.tensorInputBytes, m.tensorOutputBytes, m.tensorOtherBytes].every(
      nonnegative,
    )
  )
    return null;
  const next = m.nextnPredictLayers ?? 0;
  if (!nonnegative(next) || next >= m.blockCount) return null;
  const count = m.blockCount - next;
  if (
    m.tensorLayerBytes.reduce((sum, bytes) => sum + bytes, 0) +
      m.tensorInputBytes! +
      m.tensorOutputBytes! +
      m.tensorOtherBytes! !==
    m.tensorDataBytes
  )
    return null;
  const configured =
    gpuLayers === "all"
      ? m.blockCount + 1
      : /^\d+$/.test(gpuLayers)
        ? Number(gpuLayers)
        : null;
  if (configured === null || !nonnegative(configured)) return null;
  // Pinned llama-model.cpp counts output first in the GPU tail, including
  // declared-but-inactive MTP indices when choosing that tail.
  const start = Math.max(m.blockCount + 1 - configured, 0);
  const indices = Array.from({ length: count }, (_, index) => index).filter(
    (index) => index >= start,
  );
  const activeLayers = m.tensorLayerBytes.slice(
    0,
    options.mtpEnabled ? m.blockCount : count,
  );
  const layerTotal = activeLayers.reduce((a, b) => a + b, 0);
  const allGpuIndices = Array.from(
    { length: activeLayers.length },
    (_, index) => index,
  ).filter((index) => index >= start);
  const gpuLayerBytes = allGpuIndices.reduce(
    (sum, index) => sum + m.tensorLayerBytes![index],
    0,
  );
  const outputOnGpu = configured > 0;
  const output =
    (m.tensorOutputBytes ?? 0) +
    (outputOnGpu && m.outputEmbeddingTied
      ? (m.tensorInputEmbeddingBytes ?? 0)
      : 0);
  const gpu = gpuLayerBytes + (outputOnGpu ? output : 0);
  const cpu =
    (m.tensorInputBytes ?? 0) +
    (m.tensorOtherBytes ?? 0) +
    (layerTotal - gpuLayerBytes) +
    (outputOnGpu ? 0 : output);
  if (!nonnegative(cpu) || !nonnegative(gpu)) return null;
  const maxima = m.tensorLayerMaxBytes;
  const largest =
    maxima?.length === m.blockCount && nonnegative(m.tensorOutputMaxBytes)
      ? Math.max(
          0,
          ...allGpuIndices.map((index) => maxima[index]),
          outputOnGpu ? m.tensorOutputMaxBytes : 0,
          outputOnGpu && m.outputEmbeddingTied
            ? (m.tensorInputEmbeddingBytes ?? 0)
            : 0,
        )
      : null;
  return {
    cpuBytes: cpu,
    gpuBytes: gpu,
    sharedAliasBytes:
      options.backend === "metal" &&
      options.unifiedMemory &&
      options.useMmap !== false &&
      outputOnGpu &&
      m.outputEmbeddingTied
        ? (m.tensorInputEmbeddingBytes ?? 0)
        : 0,
    gpuLayerIndices: indices,
    largestTensorBytes: largest,
    reason: `${indices.length}/${count} decoder layers offloaded by their encoded tensor bytes; input tensors stay on CPU; output ${outputOnGpu ? "on GPU" : "on CPU"}${m.outputEmbeddingTied && outputOnGpu ? " with a separate tied embedding copy" : ""}${next && !options.mtpEnabled ? "; inactive MTP layers excluded" : ""}${options.backend === "metal" && options.unifiedMemory && options.useMmap !== false ? "; shared Metal mmap aliases counted once in the combined weight estimate (not a measured physical counter)" : ""}.`,
  };
}
