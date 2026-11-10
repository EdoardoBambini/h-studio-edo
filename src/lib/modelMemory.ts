import type { ModelMemoryMetadata } from "./types";
import runtimeArchitectures from "./llamaRuntimeArchitectures.json";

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
  /** Known layer placement for a single selected GPU. Null means unresolved. */
  cacheGpuLayerIndices?: readonly number[] | null;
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
  stateLayerBytes?: number[];
  failure?: "context" | "metadata" | "layout" | "settings";
}
export const positive = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value > 0;
const nonnegative = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const padded = (value: number) => Math.ceil(value / 256) * 256;
interface RuntimeLayout {
  cache: "kv" | "none" | "special" | "auxiliary" | "unsupported";
  sliding?: {interval?: number; denseFirst?: boolean; required?: boolean};
}
const runtimeLayouts: Readonly<Record<string, RuntimeLayout>> = runtimeArchitectures.architectures as Record<string, RuntimeLayout>;
const runtimeLayout = (architecture: string) => Object.hasOwn(runtimeLayouts, architecture) ? runtimeLayouts[architecture] : undefined;
// These native hparam loaders apply special rules already modeled below.
const specializedKv = new Set(["exaone4", "exaone-moe", "llama4", "smallthinker", "gemma2", "gemma3n", "gemma4"]);
const intervalHybrid = new Set(["qwen3next", "qwen35", "qwen35moe", "qwen4exp", "clover_moe"]);
const shortConvolution = new Set(["lfm2", "lfm2moe", "lfm3"]);
const kda = new Set(["glm5-next", "kimi-linear"]);
const hybridByHeadCount = new Set(["jamba", "plamo2", "granitehybrid", ...shortConvolution, ...kda]);
const nemotronHybrid = new Set(["nemotron_h", "nemotron_h_moe"]);
const rwkv = new Set(["rwkv6", "rwkv6qwen2", "rwkv7", "arwkv7"]);
const recurrentOnly = new Set(["mamba", "mamba2", ...rwkv]);
const hybrid = new Set([...intervalHybrid, ...hybridByHeadCount, ...nemotronHybrid, "falcon-h1"]);
const swaArchitectures = new Set([
  "gpt-oss", "llama4", "exaone4", "exaone-moe", "mimo2", "step35", "lfm2", "lfm3", "smallthinker", "afmoe",
  "gemma2",
  "gemma3",
  "gemma3n",
  "gemma4",
  "cohere2",
  "cohere2moe",
  "olmo2",
  "granite_swa",
]);
const dsaArchitectures = new Set(["deepseek32", "glm-dsa", "mistral-large4", "glm5-next"]);
const mlaArchitectures = new Set(["deepseek2", "deepseek2-ocr", "deepseek2ocr", "minicpm3", "mistral4", ...kda, ...dsaArchitectures]);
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
  const architecture = m.architecture || "";
  if (recurrentOnly.has(architecture) || architecture === "falcon-h1") return Array(layers).fill(true);
  if (hybridByHeadCount.has(architecture) || nemotronHybrid.has(architecture)) {
    if (!positive(m.blockCount)) return null;
    const mask = [];
    for (let index = 0; index < layers; index++) {
      const heads = perLayer(m.attentionHeadCounts, m.attentionHeadCount, index);
      const kv = perLayer(m.attentionHeadCountsKv, m.attentionHeadCountKv ?? heads, index);
      const feedForward = perLayer(m.feedForwardLengths, m.feedForwardLength ?? 0, index);
      if (kv === null || feedForward === null) return null;
      mask.push(kv === 0 && (!nemotronHybrid.has(architecture) || feedForward === 0));
    }
    return mask;
  }
  if (!intervalHybrid.has(architecture)) return Array(layers).fill(false);
  if (m.recurrentLayers != null) {
    if (
      m.recurrentLayers.length !== m.blockCount ||
      m.recurrentLayers.some((x) => typeof x !== "boolean")
    )
      return null;
    return m.recurrentLayers.slice(0, layers);
  }
  const interval = m.fullAttentionInterval ?? (architecture === "clover_moe" ? null : 4);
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
  const architecture = m.architecture || "";
  const ple = architecture === "qwen4exp" ? m.pleLayers?.[0] : undefined;
  if (architecture === "qwen4exp" && m.pleLayers?.length &&
      (m.pleLayers.length !== 1 || !nonnegative(ple) || !mask[ple])) return null;
  if (!mask.some(Boolean))
    return { mask, bytes: 0, layerBytes: Array(layers).fill(0) };
  let each: number;
  if (rwkv.has(architecture)) {
    const {embeddingLength, wkvHeadSize, tokenShiftCount = 2} = m;
    const shifts = tokenShiftCount ?? 2;
    if (!positive(embeddingLength) || !positive(wkvHeadSize) || !positive(shifts)) return null;
    each = 4 * embeddingLength * (shifts + wkvHeadSize);
  } else if (shortConvolution.has(architecture)) {
    if (!positive(m.embeddingLength) || !positive(m.shortConvCache)) return null;
    each = 4 * m.embeddingLength * (m.shortConvCache - 1);
  } else if (kda.has(architecture)) {
    const head = m.kdaHeadDimension;
    const heads = m.attentionHeadCounts?.[0] ?? m.attentionHeadCount;
    const conv = m.ssmConvKernel ?? 4;
    if (!positive(head) || !positive(heads) || !positive(conv)) return null;
    each = 4 * (3 * (conv - 1) * heads * head + heads * head * head);
  } else {
    const conv = m.ssmConvKernel, inner = m.ssmInnerSize, state = m.ssmStateSize;
    // Mamba1 and Jamba never load the grouped Mamba2 parameter.
    const groups = architecture === "mamba" || architecture === "jamba" ? 0 : m.ssmGroupCount;
    if (!positive(conv) || !positive(inner) || !positive(state) || !nonnegative(groups)) return null;
    each = 4 * ((conv - 1) * (inner + 2 * groups * state) + state * inner);
  }
  const layerBytes = mask.map(recurrent => recurrent ? each : 0);
  if (ple !== undefined) {
    const {pleConvKernel, pleNgramSize, hyperConnectionCount, embeddingLength} = m;
    if (!positive(pleConvKernel) || !positive(pleNgramSize) || pleNgramSize < 2 ||
        !positive(hyperConnectionCount) || hyperConnectionCount < 2 || !positive(embeddingLength)) return null;
    // The pinned runtime adds a separate f32 row for the dilated PLE history.
    layerBytes[ple] += 4 * (pleConvKernel - 1) * pleNgramSize * hyperConnectionCount * embeddingLength;
  }
  const bytes = layerBytes.reduce((sum, bytes) => sum + bytes, 0);
  if (!nonnegative(bytes)) return null;
  return {mask, bytes, layerBytes};
}

function qsaKeyRows(m: ModelMemoryMetadata, layers: number): number | null {
  const ratios = m.attentionCompressionRatios;
  const scalar = m.attentionCompressionRatio ?? 0;
  if (!nonnegative(scalar) || (ratios != null && (ratios.length !== layers || !ratios.every(nonnegative)))) return null;
  const ratio = ratios ? ratios.find(value => value > 0) ?? 0 : scalar;
  if (ratio === 1 || ratios?.some(value => value !== 0 && value !== ratio)) return null;
  // QSA allocates the raw key and its pooled key side by side.
  return ratio > 0 ? 2 : 1;
}
function slidingWindow(m: ModelMemoryMetadata): number | null {
  // Gemma2's native loader supplies this default even in older GGUF files.
  if (m.architecture === "llama4") return m.slidingWindow === 0 ? null : 8192;
  // The pinned Phi-3 loader disables SWA, even when old GGUFs declare it.
  if (m.architecture === "phi3") return null;
  if (m.architecture === "smallthinker") return positive(m.slidingWindow) ? 4096 : null;
  if (m.architecture === "exaone4") return m.blockCount === 64 ? m.slidingWindow ?? 4096 : null;
  return m.slidingWindow ?? (m.architecture === "gemma2" ? 4096 : null);
}
function swaMask(m: ModelMemoryMetadata, layers: number): boolean[] | null {
  const architecture = m.architecture || "";
  const native = runtimeLayout(architecture)?.sliding;
  if (!positive(slidingWindow(m))) return Array(layers).fill(false);
  if (!native && !swaArchitectures.has(architecture)) return null;
  if (architecture === "lfm2") {
    return recurrentMask(m, layers)?.map(recurrent => !recurrent) ?? null;
  }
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
    "gpt-oss": 2,
    llama4: 4,
    exaone4: 4,
    "exaone-moe": 4,
    smallthinker: 4,
    afmoe: 4,
  };
  const interval = m.slidingWindowInterval ?? native?.interval ?? defaults[architecture];
  if (!nonnegative(interval)) return null;
  const denseFirst = native?.denseFirst || architecture === "cohere2moe" || architecture === "smallthinker";
  return Array.from(
    { length: layers },
    (_, index) =>
      interval === 0 ||
      (denseFirst
        ? index % interval !== 0
        : index % interval < interval - 1),
  );
}
function perLayer(
  array: number[] | null | undefined,
  scalar: number | null | undefined,
  index: number,
): number | null {
  const value = array == null ? scalar : array[index];
  return nonnegative(value) ? value : null;
}

function indexerRotationBytes(width: number): number {
  let rotation = 64;
  while (width % (2 * rotation) === 0) rotation *= 2;
  return 4 * rotation * rotation;
}

/** Pinned llama_kv_cache_dsv4, one sequence, without rollback planes. */
function deepSeekCompressedCache(
  m: ModelMemoryMetadata,
  layers: number,
  total: number,
  tokens: number,
  options: MemoryOptions,
): CacheEstimate | null {
  const {attentionCompressionRatios: ratios, attentionKvSourceLayers, attentionIndexerSourceLayers, attentionKeyLength: width,
    attentionIndexerKeyLength: indexWidth, slidingWindow: window} = m;
  const microBatch = options.microBatchSize ?? 256;
  if (!ratios || ratios.length < total || !positive(width) || !positive(indexWidth) ||
    !positive(window) || !positive(microBatch)) return null;

  const v41 = m.architecture === "deepseek41";
  const csa = v41 ? 2 : 4;
  const hca = v41 ? 1 : 128;
  if (ratios.slice(0, layers).some(ratio => ratio !== 0 && ratio !== csa && ratio !== hca)) return null;
  const validSources = (indices: number[] | null | undefined) =>
    !!indices?.length && indices.every(index => nonnegative(index) && index < layers && !!ratios[index]);
  if (v41 && (!validSources(attentionKvSourceLayers) || !validSources(attentionIndexerSourceLayers))) return null;
  const owners = new Set(attentionKvSourceLayers);
  const indexOwners = new Set(attentionIndexerSourceLayers);
  const offload = options.backend && options.backend !== "cpu" && options.kvOffload !== false;
  const gpu = options.cacheGpuLayerIndices ? new Set(options.cacheGpuLayerIndices) : null;
  const mirrored = new Set<number>();
  const cacheType = options.cacheTypeK ?? "f16";
  const compressedRow = cacheRowBytes(v41 ? width + indexWidth : width, cacheType);
  const indexRow = cacheRowBytes(indexWidth, cacheType);
  if (compressedRow === null || indexRow === null) return null;
  const rawTokens = options.swaFull ? tokens : padded(Math.min(tokens, window + microBatch));
  const layerBytes: number[] = [], stateLayerBytes: number[] = [], layerAllocationBytes: number[] = [];
  let source = -1, indexSource = -1;
  for (let index = 0; index < total; index++) {
    const heads = perLayer(m.attentionHeadCountsKv, m.attentionHeadCountKv ?? m.attentionHeadCount, index);
    const rawRow = positive(heads) ? cacheRowBytes((m.attentionKeyLengthSwa ?? width) * heads, cacheType) : null;
    if (rawRow === null) return null;
    const raw = rawTokens * rawRow;
    const ratio = index < layers ? ratios[index] : 0;
    if (ratio && v41) {
      if (owners.has(index)) source = index;
      if (indexOwners.has(index)) indexSource = index;
      if (source < 0 || indexSource < source || ratios[source] !== ratio || ratios[indexSource] !== ratio) return null;
    }
    const ownsState = !!ratio && (!v41 || source === index);
    // V4.1 can place a mirror on the other device. Unresolved placement uses
    // an upper bound, since a free-memory fit may split the model differently.
    const needsMirror = ratio && v41 && source !== index && offload &&
      (gpu === null || (gpu.has(source) !== gpu.has(index) && !mirrored.has(source)));
    if (needsMirror) mirrored.add(source);
    const cells = ratio ? padded(Math.ceil(tokens / ratio)) : 0;
    const compressed = ownsState || needsMirror ? cells * compressedRow : 0;
    const indexed = !v41 && ratio === csa;
    const indexer = indexed ? cells * indexRow : 0;
    const rotation = indexed ? indexerRotationBytes(indexWidth) : 0;
    const compressorState = ownsState ? 4 * ratio * width * (indexed ? 4 : 1) : 0;
    const indexerState = indexed ? 4 * ratio * 4 * indexWidth : 0;
    const state = 2 * (compressorState + indexerState);
    const bytes = raw + compressed + indexer + rotation;
    if (![bytes, state].every(nonnegative)) return null;
    layerBytes.push(bytes);
    stateLayerBytes.push(state);
    layerAllocationBytes.push(Math.max(raw, compressed, indexer, rotation, compressorState, indexerState));
  }
  const bytes = layerBytes.reduce((sum, value) => sum + value, 0);
  const stateBytes = stateLayerBytes.reduce((sum, value) => sum + value, 0);
  if (![bytes, stateBytes].every(nonnegative)) return null;
  return {bytes, stateBytes, layerBytes, stateLayerBytes, layerAllocationBytes,
    largestAllocationBytes: layerAllocationBytes.reduce((largest, value) => Math.max(largest, value), 0),
    paddedTokens: tokens,
    reason: `Compressed K-only cache, sliding raw cache and f32 compressor state.${v41 && offload && gpu === null ? " Upper bound includes possible copies across devices." : ""}`,
  };
}
/** Mirrors pinned llama-context, llama-kv-cache/iswwa and model memory filters.
 * Includes encoded cache tensors, not backend allocation overhead. */
export function estimateCache(
  m: ModelMemoryMetadata | null,
  context: number,
  options: MemoryOptions = {},
): CacheEstimate {
  const fail = (reason: string, pad: number | null = null, failure: CacheEstimate["failure"] = "metadata"): CacheEstimate => ({
    bytes: null,
    reason,
    paddedTokens: pad,
    layerBytes: null,
    layerAllocationBytes: null,
    largestAllocationBytes: null,
    stateBytes: null,
    failure,
  });
  if (!positive(context) || context > 2147483647)
    return fail("A valid context allocation is needed to estimate KV memory.", null, "context");
  const tokens = padded(context);
  if (!m)
    return fail(
      "Inspect the GGUF header to read layer and attention dimensions; KV-cache memory is unknown.",
      tokens,
    );
  const architecture = m.architecture || "",
    native = runtimeLayout(architecture),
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
  const decisionModel = m.causalAttention === false &&
    (architecture === "lfm3" || (architecture === "lfm2" && positive(m.decisionBlockCount)));
  if (native?.cache === "none" || decisionModel) {
    const layerBytes = Array(layers).fill(0);
    return {
      bytes: 0, stateBytes: 0, paddedTokens: tokens, layerBytes,
      layerAllocationBytes: layerBytes, largestAllocationBytes: 0,
      reason: "This model does not keep an autoregressive KV cache.",
    };
  }
  for (const values of [m.attentionHeadCounts, m.attentionHeadCountsKv, m.feedForwardLengths]) {
    if (values != null && (values.length !== total || !values.every(nonnegative))) {
      return fail("Per-layer GGUF dimensions do not match the declared layer count.", tokens);
    }
  }
  if (architecture === "deepseek4" || architecture === "deepseek41") {
    return deepSeekCompressedCache(m, layers, total, tokens, options)
      ?? fail("The compressed attention cache dimensions or source layers are missing or inconsistent.", tokens);
  }
  const isHybrid = hybrid.has(architecture);
  const isRecurrent = recurrentOnly.has(architecture);
  const usesMla = mlaArchitectures.has(architecture);
  const isMla =
    usesMla &&
    positive(m.attentionKeyLengthMla) &&
    positive(m.attentionValueLengthMla) &&
    positive(m.attentionKvLoraRank);
  if (usesMla && !isMla)
    return fail("The compressed MLA cache dimensions are incomplete.", tokens);
  if (
    (native?.cache !== "kv" && !specializedKv.has(architecture) && !isHybrid && !isRecurrent && !isMla) ||
    (m.hasRecurrentState && !isHybrid && !isRecurrent)
  )
    return fail(
      `The ${architecture || "unknown"} architecture has an unsupported runtime memory layout.`,
      tokens, "layout",
    );
  if (m.attentionKeyLengths != null || m.attentionValueLengths != null)
    return fail(
      "The pinned runtime requires scalar K/V head lengths; these per-layer key/value arrays cannot be estimated as a supported layout.",
      tokens, "layout",
    );
  if (
    m.hasPerLayerAttention && native?.cache !== "kv" &&
    !m.attentionHeadCounts &&
    !m.attentionHeadCountsKv &&
    !m.slidingWindowPattern &&
    !m.attentionIndexerTypes &&
    !m.attentionKvSourceMap &&
    !(architecture === "qwen4exp" && m.attentionCompressionRatios)
  )
    return fail(
      "Unrecognized per-layer attention metadata prevents a reliable cache estimate.",
      tokens, "layout",
    );
  const state = hybridState(m, layers);
  if (!state)
    return fail(
      "The hybrid attention mask or recurrent-state dimensions are missing or inconsistent.",
      tokens,
    );
  const window = slidingWindow(m);
  if (native?.sliding?.required && !positive(window))
    return fail("The required sliding-window size is missing from the GGUF header.", tokens);
  if (positive(window) && !native?.sliding && !swaArchitectures.has(architecture))
    return fail("This architecture's sliding-window layout is not supported.", tokens, "layout");
  const sliding = swaMask(m, layers);
  if (!sliding)
    return fail(
      "Sliding-window layout is missing or not supported for this architecture.",
      tokens,
    );
  const rows: {
    key: number;
    value: number;
    indexer: boolean;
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
    return fail("A valid micro-batch size is required.", tokens, "settings");
  const initialHeads = m.attentionHeadCounts?.[0] ?? m.attentionHeadCount;
  const defaultHeadLength = positive(initialHeads) && positive(m.embeddingLength) && m.embeddingLength % initialHeads === 0
    ? m.embeddingLength / initialHeads
    : null;
  const isDsa = dsaArchitectures.has(architecture);
  const isQsa = architecture === "qwen4exp";
  const { attentionIndexerTypes: indexerTypes, attentionKvSourceMap: kvSource } = m;
  const poolRows = isQsa ? qsaKeyRows(m, total) : architecture === "glm5-next" ? 3 : 1;
  const k = options.cacheTypeK ?? "f16", v = options.cacheTypeV ?? "f16";
  const indexerRow = (isDsa || isQsa) && poolRows !== null && positive(m.attentionIndexerKeyLength)
    ? cacheRowBytes(m.attentionIndexerKeyLength * poolRows, k) : null;
  if (isQsa && indexerRow === null) return fail("The QSA key-cache dimensions are missing or inconsistent.", tokens);
  if (isDsa && (
    !isMla || indexerRow === null ||
    (architecture === "glm5-next" && (!positive(m.attentionIndexerPoolSize) || m.attentionIndexerPoolSize < 2)) ||
    (m.attentionIndexerType != null && m.attentionIndexerType !== 0 && m.attentionIndexerType !== 1) ||
    (indexerTypes != null && (indexerTypes.length !== layers || indexerTypes.some(value => value !== 0 && value !== 1))) ||
    (kvSource != null && (kvSource.length !== layers || kvSource.some((value, index) => !nonnegative(value) || value > index)))
  )) return fail("The sparse-attention cache layout is missing or inconsistent.", tokens);
  for (let index = 0; index < layers; index++) {
    const heads = perLayer(
      m.attentionHeadCounts,
      m.attentionHeadCount,
      index,
    );
    const kv = perLayer(
      m.attentionHeadCountsKv,
      m.attentionHeadCountKv ?? heads,
      index,
    );
    if (
      (state.mask[index] && architecture !== "falcon-h1") ||
      (nemotronHybrid.has(architecture) && (perLayer(m.feedForwardLengths, m.feedForwardLength ?? 0, index) ?? 0) > 0) ||
      index >= sharedStart ||
      ((heads === 0 || kv === 0) &&
        (m.attentionHeadCounts != null || m.attentionHeadCountsKv != null))
    ) {
      rows.push({ key: 0, value: 0, indexer: false, tokens, skip: true });
      continue;
    }
    if (!positive(heads) || !positive(kv) || kv > heads || heads % kv)
      return fail(
        "Layer count or attention / KV head dimensions are missing or inconsistent.",
        tokens,
      );
    const key = (sliding[index] ? m.attentionKeyLengthSwa : null) ?? m.attentionKeyLength ?? defaultHeadLength;
    const value = (sliding[index] ? m.attentionValueLengthSwa : null) ?? m.attentionValueLength ?? defaultHeadLength;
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
        ? padded(Math.min(tokens, window! + ubatch))
        : tokens;
    const ownKv = !isDsa || kvSource == null || kvSource[index] === index;
    const indexer = isQsa || isDsa && (indexerTypes?.[index] ?? m.attentionIndexerType ?? 1) === 1;
    rows.push({
      key: ownKv ? key * kv : 0,
      value: ownKv && !isMla ? value * kv : 0,
      indexer,
      tokens: cells,
      skip: false,
    });
  }
  if (
    v !== "f16" &&
    v !== "bf16" &&
    v !== "f32" &&
    options.flashAttention !== "on"
  )
    return fail(
      "Quantized V cache requires confirmed Flash Attention in the pinned runtime.",
      tokens, "settings",
    );
  let maxV = rows.reduce((maximum, row) => Math.max(maximum, row.value), 0);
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
      );
      const headsKv = perLayer(
        m.attentionHeadCountsKv,
        m.attentionHeadCountKv ?? heads,
        index,
      );
      if (headsKv === 0) continue;
      const value = allSliding[index]
        ? (m.attentionValueLengthSwa ?? m.attentionValueLength ?? defaultHeadLength)
        : (m.attentionValueLength ?? defaultHeadLength);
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
        tokens, "settings",
      );
    const kBytes = key * row.tokens,
      vBytes = value * row.tokens;
    const indexBytes = row.indexer ? (indexerRow ?? 0) * row.tokens : 0;
    // The pinned ordinary DSA worker also keeps a fixed f32 Hadamard matrix
    // for each indexer, even with an f16 KV cache. GLM5-Next's k-pool does not.
    const indexRotation = row.indexer && isDsa && architecture !== "glm5-next"
      ? indexerRotationBytes(m.attentionIndexerKeyLength!) : 0;
    if (!nonnegative(kBytes) || !nonnegative(vBytes) || !nonnegative(indexBytes))
      return fail(
        "The KV-cache calculation exceeds the supported numeric range.",
        tokens,
      );
    const layerLargest = Math.max(kBytes, vBytes, indexBytes, indexRotation);
    largest = Math.max(largest, layerLargest);
    layerBytes.push(kBytes + vBytes + indexBytes + indexRotation);
    layerAllocationBytes.push(layerLargest);
  }
  const bytes = layerBytes.reduce((a, b) => a + b, 0);
  if (!nonnegative(bytes))
    return fail(
      "The KV-cache calculation exceeds the supported numeric range.",
      tokens,
    );
  return {
    bytes,
    reason: rows.every(row => row.skip) ? "This layout uses recurrent state instead of a token KV cache."
      : `${layers} model layers; ${tokens.toLocaleString("en-US")} cache tokens; ${k} K / ${v} V${sliding.some(Boolean) ? `; sliding cache ${options.swaFull ? "full context" : "window + micro-batch"}` : ""}${isMla ? "; compressed MLA K-only cache" : ""}${isDsa || isQsa ? "; sparse attention index cache included" : ""}${options.flashAttention !== "on" && new Set(rows.map((row) => row.value)).size > 1 ? "; conservative V padding without confirmed Flash Attention" : ""}.`,
    paddedTokens: tokens,
    layerBytes,
    layerAllocationBytes,
    largestAllocationBytes: largest,
    stateBytes: state.bytes,
    stateLayerBytes: state.layerBytes,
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
