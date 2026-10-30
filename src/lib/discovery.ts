import type { HubFile, HubModel, MemoryKind, ModelMemoryMetadata } from "./types";
import { declaredModelContext, resolveContextSize } from "./modelContext";

const GiB = 1024 ** 3;
export interface FitHardware {
  os: string;
  memoryTopology?: MemoryKind;
  memoryTotalBytes: number;
  memoryUsedBytes: number;
  gpu: {
    memoryKind?: MemoryKind;
    memoryTotalBytes: number | null;
    memoryUsedBytes: number | null;
  } | null;
}
export interface ModelFit {
  tone: "success" | "warning" | "error" | "neutral";
  label: string;
  reason: string;
  confidence: "metadata" | "incomplete";
  diskBytes: number | null;
  weightsBytes: number | null;
  weightsSource: "tensor-data" | "file-proxy" | null;
  kvCacheBytes: number | null;
  kvCacheReason: string;
  recurrentStateBytes: number | null;
  runtimeReserveBytes: number | null;
  estimatedBytes: number | null;
  contextTokens: number | null;
  ramCapacityBytes: number | null;
  vramCapacityBytes: number | null;
  ramAvailableBytes: number | null;
  vramAvailableBytes: number | null;
  currentHeadroomInsufficient: boolean | null;
  placement: "cpu" | "gpu" | "shared" | "split" | "unknown";
}
function gib(value: number) {
  return `${(value / GiB).toFixed(1)} GiB`;
}
function positiveInteger(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}
// These use a conventional uniform full-attention KV layout. Recurrent,
// sliding-window, MLA and per-layer layouts require a runtime estimator.
const STANDARD_ATTENTION = new Set([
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
]);

export function estimateKvCache(
  metadata: ModelMemoryMetadata | null,
  context: number,
): { bytes: number | null; reason: string; paddedTokens: number | null } {
  if (declaredModelContext(context) === null)
    return {
      bytes: null,
      reason: "A valid context allocation is needed to estimate KV memory.",
      paddedTokens: null,
    };
  const paddedTokens = Math.ceil(context / 256) * 256;
  if (!metadata)
    return {
      bytes: null,
      reason:
        "Inspect the GGUF header to read layer and attention dimensions; KV-cache memory is unknown.",
      paddedTokens,
    };
  const hybrid = ["qwen35", "qwen35moe"].includes(metadata.architecture || "");
  if (
    (!hybrid && metadata.hasRecurrentState) ||
    metadata.hasPerLayerAttention ||
    (metadata.slidingWindow || 0) > 0 ||
    (!hybrid &&
      !STANDARD_ATTENTION.has(metadata.architecture?.toLowerCase() || ""))
  ) {
    return {
      bytes: null,
      reason: `The ${metadata.architecture || "unknown"} architecture has an unsupported or nonuniform layout. Recurrent state, sliding-window attention and MLA need a runtime-specific estimator.`,
      paddedTokens,
    };
  }
  const layout = hybrid ? hybridLayout(metadata) : null;
  if (hybrid && !layout)
    return {
      bytes: null,
      reason:
        "The hybrid attention mask or recurrent-state dimensions are missing or inconsistent.",
      paddedTokens,
    };
  const layers = layout?.attentionLayers ?? metadata.blockCount,
    heads = metadata.attentionHeadCount,
    // GGUF/llama.cpp specify ordinary multi-head attention when this optional
    // key is absent. An explicitly invalid value must still fail validation.
    kvHeads = metadata.attentionHeadCountKv ?? heads;
  if (
    !positiveInteger(layers) ||
    !positiveInteger(heads) ||
    !positiveInteger(kvHeads) ||
    kvHeads > heads ||
    heads % kvHeads !== 0
  ) {
    return {
      bytes: null,
      reason:
        "Layer count or attention / KV head dimensions are missing or inconsistent.",
      paddedTokens,
    };
  }
  const derivedHead =
    positiveInteger(metadata.embeddingLength) &&
    metadata.embeddingLength % heads === 0
      ? metadata.embeddingLength / heads
      : null;
  const key = positiveInteger(metadata.attentionKeyLength)
    ? metadata.attentionKeyLength
    : derivedHead;
  const value = positiveInteger(metadata.attentionValueLength)
    ? metadata.attentionValueLength
    : derivedHead;
  if (!positiveInteger(key) || !positiveInteger(value))
    return {
      bytes: null,
      reason:
        "Key/value head dimensions cannot be determined from this GGUF header.",
      paddedTokens,
    };
  const bytes = paddedTokens * layers * kvHeads * (key + value) * 2;
  if (!Number.isSafeInteger(bytes) || bytes <= 0)
    return {
      bytes: null,
      reason: "The KV-cache calculation exceeds the supported numeric range.",
      paddedTokens,
    };
  return {
    bytes,
    reason: `${layers} ${hybrid ? "full-attention layers" : "layers"} × ${kvHeads} KV heads × (${key} K + ${value} V) dimensions × ${paddedTokens.toLocaleString(
      "en-US",
    )} cache tokens × 2 bytes (f16).`,
    paddedTokens,
  };
}

// Pinned llama.cpp qwen35{moe}, hparams and memory_recurrent: one sequence,
// f32 recurrent state, no speculative rollback rows. MTP blocks are excluded.
export function hybridLayout(
  m: ModelMemoryMetadata,
): { attentionLayers: number; stateBytes: number } | null {
  const total = m.blockCount,
    next = m.nextnPredictLayers ?? 0;
  if (
    !positiveInteger(total) ||
    !Number.isInteger(next) ||
    next < 0 ||
    next >= total
  )
    return null;
  const layers = total - next;
  let recurrent: number;
  if (m.recurrentLayers != null) {
    if (
      m.recurrentLayers.length !== total ||
      m.recurrentLayers.some((v) => typeof v !== "boolean")
    )
      return null;
    recurrent = m.recurrentLayers.slice(0, layers).filter(Boolean).length;
  } else {
    // Runtime's explicit architecture default is four, not a guessed model value.
    const interval = m.fullAttentionInterval ?? 4;
    if (!positiveInteger(interval)) return null;
    recurrent = layers - Math.floor(layers / interval);
  }
  const conv = m.ssmConvKernel,
    inner = m.ssmInnerSize,
    state = m.ssmStateSize,
    groups = m.ssmGroupCount;
  if (![conv, inner, state, groups].every(positiveInteger)) return null;
  const bytes =
    recurrent *
    4 *
    ((conv! - 1) * (inner! + 2 * groups! * state!) + state! * inner!);
  if (!Number.isSafeInteger(bytes) || bytes < 0 || layers <= recurrent)
    return null;
  return { attentionLayers: layers - recurrent, stateBytes: bytes };
}

/** A metadata-based planning estimate, never an observed RAM/VRAM allocation. */
export function modelFit(
  file: Pick<HubFile, "sizeBytes" | "isAuxiliary" | "unsupportedReason">,
  hardware: FitHardware | null,
  contextSize: number,
  gpuLayers = "all",
  metadata: ModelMemoryMetadata | null = null,
): ModelFit {
  const diskBytes = positiveInteger(file.sizeBytes) ? file.sizeBytes : null;
  const tensorBytes =
    positiveInteger(metadata?.tensorDataBytes) &&
    (diskBytes === null || metadata.tensorDataBytes <= diskBytes)
      ? metadata.tensorDataBytes
      : null;
  const weightsBytes = tensorBytes || diskBytes;
  const contextTokens = resolveContextSize(contextSize, metadata?.contextLength);
  const kv = contextSize === 0 && contextTokens === null
    ? { bytes: null, reason: "The model maximum is not available until its GGUF header is inspected.", paddedTokens: null }
    : estimateKvCache(metadata, contextTokens ?? 0);
  const hybrid =
    metadata && ["qwen35", "qwen35moe"].includes(metadata.architecture || "");
  const recurrentStateBytes = hybrid
    ? (hybridLayout(metadata)?.stateBytes ?? null)
    : metadata?.hasRecurrentState
      ? null
      : 0;
  // Compute graphs and allocator overhead depend on the backend, batch size and
  // flash attention. This is an explicit reserve, not a fabricated measurement.
  const runtimeReserveBytes =
    weightsBytes === null
      ? null
      : Math.ceil(Math.max(GiB, weightsBytes * 0.1) + (kv.bytes || 0) * 0.05);
  const estimate =
    weightsBytes !== null &&
    kv.bytes !== null &&
    recurrentStateBytes !== null &&
    runtimeReserveBytes !== null
      ? weightsBytes + kv.bytes + recurrentStateBytes + runtimeReserveBytes
      : null;
  const estimatedBytes =
    estimate !== null && Number.isSafeInteger(estimate) ? estimate : null;
  const base: ModelFit = {
    tone: "neutral",
    label: "Memory not estimated",
    reason: "",
    confidence: estimatedBytes !== null ? "metadata" : "incomplete",
    diskBytes,
    weightsBytes,
    weightsSource: tensorBytes
      ? "tensor-data"
      : diskBytes
        ? "file-proxy"
        : null,
    kvCacheBytes: kv.bytes,
    kvCacheReason: kv.reason,
    recurrentStateBytes,
    runtimeReserveBytes,
    estimatedBytes,
    contextTokens,
    ramCapacityBytes: null,
    vramCapacityBytes: null,
    ramAvailableBytes: null,
    vramAvailableBytes: null,
    currentHeadroomInsufficient: null,
    placement: "unknown",
  };
  if (file.unsupportedReason)
    return {
      ...base,
      label: "Import required",
      reason: file.unsupportedReason,
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (file.isAuxiliary)
    return {
      ...base,
      label: "Auxiliary",
      reason:
        "Add this file's weights and runtime state to a compatible primary model. This is not a standalone memory fit estimate.",
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (weightsBytes === null)
    return {
      ...base,
      label: "Size unavailable",
      reason:
        "The publisher has not provided a usable file size or tensor-data size.",
    };
  const components = `Weights: approximately ${gib(weightsBytes)}${
    tensorBytes
      ? " from encoded tensor data"
      : " using the GGUF file as a proxy, not measured RAM"
  }. ${
    kv.bytes === null ? kv.reason : `KV cache: ${gib(kv.bytes)}. ${kv.reason}`
  } Recurrent state: ${recurrentStateBytes === null ? "unknown" : gib(recurrentStateBytes)} (one sequence, no draft rollback). Working-buffer / allocator reserve: ${gib(
    runtimeReserveBytes!,
  )} (at least 1 GiB or 10% of weights, plus 5% of known KV). `;
  const limits =
    "This is a planning estimate, not a load test or speed prediction. Backend repacking, flash attention, batching, drafts and vision projectors can change actual allocation.";
  if (!hardware || !positiveInteger(hardware.memoryTotalBytes))
    return {
      ...base,
      label: "Hardware unavailable",
      reason: components + "Local memory telemetry is unavailable. " + limits,
    };
  const ramReserve = Math.max(2 * GiB, hardware.memoryTotalBytes * 0.05);
  const ram = Math.max(0, hardware.memoryTotalBytes - ramReserve);
  const ramAvailable =
    Number.isFinite(hardware.memoryUsedBytes) && hardware.memoryUsedBytes >= 0
      ? Math.max(0, ram - hardware.memoryUsedBytes)
      : null;
  // Native topology handles UMA on Windows/Linux too; OS names cannot tell
  // dedicated VRAM apart from a firmware reservation inside shared RAM.
  const sharedMemory = hardware.memoryTopology === "unified";
  const cpuOnly = gpuLayers === "0";
  const gpuTotal =
    !sharedMemory && !cpuOnly && hardware.gpu?.memoryKind === "dedicated" && positiveInteger(hardware.gpu.memoryTotalBytes)
      ? hardware.gpu.memoryTotalBytes
      : null;
  const gpuUsed = hardware.gpu?.memoryUsedBytes;
  const vram =
    gpuTotal === null
      ? null
      : Math.max(0, gpuTotal - Math.max(0.5 * GiB, gpuTotal * 0.05));
  const vramAvailable =
    gpuTotal !== null &&
    typeof gpuUsed === "number" &&
    Number.isFinite(gpuUsed) &&
    gpuUsed >= 0
      ? Math.max(0, vram! - gpuUsed)
      : null;
  const placement = cpuOnly
    ? "cpu"
    : sharedMemory
      ? "shared"
      : gpuLayers === "all"
        ? "gpu"
        : "split";
  const measured = {
    ...base,
    ramCapacityBytes: ram,
    vramCapacityBytes: vram,
    ramAvailableBytes: ramAvailable,
    vramAvailableBytes: vramAvailable,
    currentHeadroomInsufficient:
      estimatedBytes === null
        ? null
        : cpuOnly || sharedMemory
          ? ramAvailable === null
            ? null
            : estimatedBytes > ramAvailable
          : gpuLayers === "all" && vramAvailable !== null
            ? estimatedBytes > vramAvailable ||
              (ramAvailable !== null && ramAvailable < GiB)
            : null,
    placement,
  } as ModelFit;
  const budgets = `Capacity after safety headroom: ${gib(ram)} RAM${
    vram === null ? "" : `; ${gib(vram)} dedicated VRAM`
  }. Current available memory${
    ramAvailable === null ? " is unavailable" : `: ${gib(ramAvailable)} RAM`
  }${
    vramAvailable === null ? "" : `; ${gib(vramAvailable)} dedicated VRAM`
  }. Current usage includes loaded models. The router unloads its previous primary model before loading another; other applications may still need to release memory. `;
  const reason =
    components +
    budgets +
    (measured.currentHeadroomInsufficient
      ? "Current available memory is below this estimate. "
      : "") +
    limits;
  const combinedUpperBound = ram + (vram || 0);
  if (estimatedBytes === null) {
    const capacityKnown = cpuOnly || sharedMemory || vram !== null;
    const exceeds = capacityKnown && weightsBytes > combinedUpperBound;
    return {
      ...measured,
      tone: exceeds ? "error" : "warning",
      label: exceeds
        ? "Weights exceed memory capacity"
        : metadata
          ? "State estimate unavailable"
          : vram !== null && weightsBytes < vram
            ? "GPU candidate · checking context"
            : weightsBytes < ram
              ? "RAM candidate · checking context"
              : "Memory fit needs checking",
      reason:
        reason +
        " Total runtime memory is unknown until the missing model state can be estimated.",
    };
  }
  if (metadata?.contextLength && contextTokens! > metadata.contextLength)
    return {
      ...measured,
      tone: "warning",
      label: "Context exceeds model metadata",
      reason:
        reason +
        ` Requested context exceeds the published ${metadata.contextLength.toLocaleString(
          "en-US",
        )} token context; memory fit does not establish extended-context support.`,
    };
  if (cpuOnly)
    return {
      ...measured,
      tone: estimatedBytes <= ram ? "success" : "error",
      label:
        estimatedBytes <= ram
          ? "Fits RAM capacity · estimate"
          : "Exceeds RAM capacity",
      reason,
    };
  if (sharedMemory)
    return {
      ...measured,
      tone: estimatedBytes > ram ? "error" : "warning",
      label:
        estimatedBytes > ram
          ? "Exceeds shared-memory capacity"
          : "Shared-memory estimate",
      reason:
        reason +
        " CPU and GPU share one memory pool. The GPU allocation budget is not measured, so GPU fit is not confirmed.",
    };
  if (vram === null)
    return {
      ...measured,
      tone: "warning",
      label: "GPU memory unavailable",
      reason:
        reason +
        " Dedicated GPU placement cannot be assessed without its memory capacity; RAM is not a substitute for VRAM.",
    };
  if (estimatedBytes > combinedUpperBound)
    return {
      ...measured,
      tone: "error",
      label: "Exceeds memory capacity",
      reason,
    };
  if (gpuLayers !== "all")
    return {
      ...measured,
      tone: "warning",
      label: "Split allocation uncertain",
      reason:
        reason +
        " Layer counts do not determine an exact RAM/VRAM split because layers and output tensors differ in size. RAM and VRAM are not interchangeable pools.",
    };
  if (estimatedBytes <= vram && ram >= GiB)
    return {
      ...measured,
      tone: "success",
      label: "Fits GPU capacity · estimate",
      reason: reason + " Additional host staging memory is not measured.",
    };
  return {
    ...measured,
    tone: "warning",
    label: "Reduce GPU offload or context",
    reason:
      reason +
      " The full-GPU estimate exceeds the VRAM capacity or host staging allowance. Partial CPU offload must be configured explicitly.",
  };
}

export function downloadAvailability(
  repo: string,
  file: HubFile,
  jobs: import("./types").DownloadJob[],
) {
  if (file.localPath)
    return {
      blocked: true,
      label:
        file.localMatch === "receipt" || file.localMatch === "destination"
          ? "Downloaded"
          : file.localMatch === "destination-conflict"
            ? "File already exists"
            : "Found locally",
      reason:
        file.localMatch === "name-size"
          ? `A file with the same name and size is in your library: ${file.localPath}. Its contents have not been compared by hash.`
          : `Already present at ${file.localPath}. Delete or move the local file before downloading again.`,
    };
  if (
    jobs.some(
      (job) =>
        job.repo === repo &&
        job.file === file.name &&
        ["queued", "downloading", "verifying"].includes(job.state),
    )
  )
    return {
      blocked: true,
      label: "Downloading",
      reason: "This file is already being downloaded.",
    };
  return { blocked: false, label: null, reason: null };
}

export function quantization(name: string): string | null {
  return (
    name
      .match(
        /(?:^|[.\/_-])((?:IQ[1-4]_[A-Z0-9_]+|Q[2-8](?:_K(?:_[A-Z])?|_[0-9])?|BF16|F16|F32|MXFP4))(?=[.\/_-]|$)/i,
      )?.[1]
      .toUpperCase() || null
  );
}

export function mergeRepositories(
  previous: HubModel[],
  incoming: HubModel[],
): HubModel[] {
  const seen = new Set(previous.map((model) => model.id));
  return [
    ...previous,
    ...incoming.filter((model) => {
      if (seen.has(model.id)) return false;
      seen.add(model.id);
      return true;
    }),
  ];
}

/** Invalidates work immediately on input changes, before the debounce finishes. */
export class LatestRequest {
  private controller: AbortController | null = null;
  begin(): AbortSignal {
    this.controller?.abort();
    this.controller = new AbortController();
    return this.controller.signal;
  }
  cancel() {
    this.controller?.abort();
    this.controller = null;
  }
}
