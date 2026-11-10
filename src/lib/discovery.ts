import type {
  HubFile,
  HubModel,
  MemoryKind,
  ModelMemoryMetadata,
  ModelHeaderInspection,
} from "./types";
import { AUTO_CONTEXT, resolveContextSize } from "./modelContext";
import {
  estimateCache,
  weightPlacement,
  type MemoryOptions,
} from "./modelMemory";
export type { MemoryOptions } from "./modelMemory";

const GiB = 1024 ** 3;

/** Header evidence overrides catalog naming hints, without clearing independent
 * restrictions such as incomplete split downloads or missing checksums. */
export function applyModelInspection(
  file: HubFile,
  inspection?: ModelHeaderInspection | null,
): HubFile {
  if (!inspection) return file;
  const complete = inspection.tensorInfoComplete === true;
  const role =
    complete && inspection.role && inspection.role !== "unknown"
      ? inspection.role
      : file.role;
  const compatibilityError = complete
    ? (inspection.compatibilityError ?? null)
    : file.compatibilityError;
  const namingRestriction =
    !!file.compatibilityError &&
    file.unsupportedReason === file.compatibilityError;
  return {
    ...file,
    role,
    isAuxiliary:
      role && role !== "unknown"
        ? ["projector", "draft", "adapter"].includes(role)
        : file.isAuxiliary,
    compatibilityError,
    architectureError: inspection.architectureError,
    formatRole: inspection.formatRole,
    splitIssue: inspection.splitIssue,
    unsupportedReason:
      compatibilityError ||
      inspection.splitIssue ||
      (complete && namingRestriction ? null : file.unsupportedReason),
  };
}
export interface FitHardware {
  os: string;
  memoryTopology?: MemoryKind;
  memoryTotalBytes: number;
  memoryUsedBytes: number;
  gpu: {
    memoryKind?: MemoryKind;
    memoryTotalBytes: number | null;
    memoryUsedBytes: number | null;
    allocationBudgetBytes?: number | null;
    maxAllocationBytes?: number | null;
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
  ramEstimateBytes?: number | null;
  vramEstimateBytes?: number | null;
  weightsRamBytes?: number | null;
  weightsVramBytes?: number | null;
  allocationBudgetBytes?: number | null;
  maxAllocationBytes?: number | null;
  largestAllocationBytes?: number | null;
  auxiliaryBytes?: number | null;
  placementReason?: string;
  runtimeReserveReason?: string;
}
function gib(value: number) {
  return `${(value / GiB).toFixed(1)} GiB`;
}
function positiveInteger(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}
export function estimateKvCache(
  metadata: ModelMemoryMetadata | null,
  context: number,
  options: MemoryOptions = {},
) {
  return estimateCache(metadata, context, options);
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
  file: Pick<
    HubFile,
    | "sizeBytes"
    | "isAuxiliary"
    | "unsupportedReason"
    | "compatibilityError"
    | "architectureError"
    | "formatRole"
    | "splitIssue"
    | "role"
  >,
  hardware: FitHardware | null,
  contextSize: number,
  gpuLayers = "all",
  metadata: ModelMemoryMetadata | null = null,
  options: MemoryOptions = {},
): ModelFit {
  const explicitBackend = options.backend;
  if (options.backend === "cpu") gpuLayers = "0";
  options = {
    ...options,
    unifiedMemory: hardware?.memoryTopology === "unified",
    backend:
      options.backend ||
      (hardware?.os === "Darwin" && hardware.memoryTopology === "unified"
        ? "metal"
        : undefined),
  };
  const diskBytes = positiveInteger(file.sizeBytes) ? file.sizeBytes : null;
  const tensorBytes =
    positiveInteger(metadata?.tensorDataBytes) &&
    (diskBytes === null || metadata.tensorDataBytes <= diskBytes)
      ? metadata.tensorDataBytes
      : null;
  const distribution = weightPlacement(metadata, gpuLayers, options);
  const weightsBytes = distribution
    ? distribution.cpuBytes +
      distribution.gpuBytes -
      distribution.sharedAliasBytes
    : tensorBytes || diskBytes;
  const contextTokens = resolveContextSize(
    contextSize,
    metadata?.contextLength,
  );
  const kv =
    contextTokens === null && (contextSize === 0 || contextSize === AUTO_CONTEXT)
      ? {
          bytes: null,
          reason:
            contextSize === AUTO_CONTEXT
              ? "Auto context sets the KV cache size when the model loads."
              : "The model maximum is not available until its GGUF header is inspected.",
          paddedTokens: null,
        }
      : estimateKvCache(metadata, contextTokens ?? 0, {
          ...options,
          cacheGpuLayerIndices: options.backend === "unknown" ? null : distribution?.gpuLayerIndices ?? null,
        });
  const recurrentStateBytes =
    "stateBytes" in kv ? kv.stateBytes : metadata?.hasRecurrentState ? null : 0;
  const ubatch = options.microBatchSize ?? 256;
  const batch = options.batchSize ?? 512;
  const effectiveBatch = Math.min(ubatch, batch, contextTokens ?? ubatch);
  const heads = Math.max(
    metadata?.attentionHeadCount || 0,
    ...(metadata?.attentionHeadCounts || [0]),
  );
  const activationWidth = Math.max(
    metadata?.embeddingLength || 0,
    metadata?.feedForwardLength || 0,
    ...(metadata?.feedForwardLengths || [0]),
  );
  const scores =
    options.flashAttention === "on" || kv.bytes === 0
      ? 0
      : heads * effectiveBatch * (contextTokens ?? 0) * 4;
  const activation = activationWidth * effectiveBatch * 4;
  const computeLowerBound = Math.max(scores, activation);
  const runtimeReserveBytes =
    weightsBytes === null
      ? null
      : Math.ceil(
          Math.max(
            Math.max(GiB, weightsBytes * 0.1) + (kv.bytes || 0) * 0.05,
            Number.isSafeInteger(computeLowerBound) ? computeLowerBound : 0,
          ),
        );
  const runtimeReserveReason = `Planning allowance for ${options.backend || "selected backend"}, batch ${batch} / micro-batch ${ubatch}, Flash Attention ${options.flashAttention || "auto"}. At least 1 GiB or 10% of weights plus 5% of known KV; never below the largest known attention/activation buffer. Backend scratch space and repacking remain unmeasured.`;
  let auxiliaryBytes: number | null = 0;
  let auxiliaryRamBytes: number | null = 0;
  let auxiliaryVramBytes: number | null = 0;
  let auxiliaryLargestAllocation = 0;
  let auxiliaryReason = "";
  if (options.draft) {
    const draft = options.draft.metadata;
    const draftContext = options.draft.contextTokens ?? contextTokens;
    // The runtime has independent draft cache defaults and defaults draft
    // offload to auto; it does not inherit primary GPU layers/cache types.
    const draftOptions: MemoryOptions = {
      ...options,
      backend: options.draft.backend ?? options.backend,
      cacheTypeK: "f16",
      cacheTypeV: "f16",
      kvOffload: options.draft.kvOffload ?? true,
      mtpEnabled: false,
      draft: null,
      projector: null,
    };
    const draftPlacement = weightPlacement(
      draft,
      draftOptions.backend === "cpu"
        ? "0"
        : (options.draft.gpuLayers ?? "auto"),
      draftOptions,
    );
    const draftCache = draftContext ? estimateCache(draft, draftContext, {
      ...draftOptions,
      cacheGpuLayerIndices: draftOptions.backend === "unknown" ? null : draftPlacement?.gpuLayerIndices ?? null,
    }) : null;
    if (
      !draft?.tensorFootprintComplete ||
      !positiveInteger(draft.tensorDataBytes) ||
      draftCache?.bytes == null ||
      draftCache.stateBytes == null ||
      options.draft.mode === "draft-mtp" ||
      options.draft.mode === "draft-eagle3" ||
      options.draft.mode === "draft-dspark"
    ) {
      auxiliaryBytes = null;
      auxiliaryRamBytes = auxiliaryVramBytes = null;
      auxiliaryReason +=
        " Draft weight/cache sharing or runtime state is not fully estimated.";
    } else {
      const draftWeights = draftPlacement
        ? draftPlacement.cpuBytes +
          draftPlacement.gpuBytes -
          draftPlacement.sharedAliasBytes
        : draft.tensorDataBytes +
          (draft.outputEmbeddingTied
            ? draft.tensorInputEmbeddingBytes || 0
            : 0);
      const draftReserve = Math.ceil(
        Math.max(GiB, draftWeights * 0.1) + draftCache.bytes * 0.05,
      );
      const draftSplitReserve =
        draftPlacement &&
        draftPlacement.gpuBytes > 0 &&
        draftPlacement.gpuLayerIndices.length <
          (draft.blockCount || 0) - (draft.nextnPredictLayers || 0)
          ? draftReserve
          : 0;
      auxiliaryBytes =
        draftWeights +
        draftCache.bytes +
        draftCache.stateBytes +
        draftReserve +
        draftSplitReserve;
      if (draftPlacement && draftCache.layerBytes) {
        const indices = new Set(draftPlacement.gpuLayerIndices);
        const gpuState =
          draftOptions.kvOffload === false
            ? 0
            : draftCache.layerBytes.reduce(
                (sum, bytes, index) =>
                  sum +
                  (indices.has(index)
                    ? bytes + (draftCache.stateLayerBytes?.[index] || 0)
                    : 0),
                0,
              );
        const gpuReserve = draftPlacement.gpuBytes > 0 ? draftReserve : 0;
        auxiliaryVramBytes = draftPlacement.gpuBytes + gpuState + gpuReserve;
        auxiliaryRamBytes =
          draftPlacement.cpuBytes +
          draftCache.bytes +
          draftCache.stateBytes -
          gpuState +
          (gpuReserve ? draftSplitReserve : draftReserve);
        auxiliaryLargestAllocation = Math.max(
          draftPlacement.largestTensorBytes || 0,
          ...(draftOptions.kvOffload !== false
            ? draftPlacement.gpuLayerIndices.map(
                (index) => draftCache.layerAllocationBytes?.[index] || 0,
              )
            : [0]),
        );
      } else {
        auxiliaryRamBytes = auxiliaryVramBytes = null;
      }
      auxiliaryReason +=
        " Draft encoded weights, configured-context f16 cache and a separate compute allowance are included.";
      if (!draftPlacement)
        auxiliaryReason +=
          " Draft offload is automatic or unknown; its RAM/VRAM split is not predicted.";
    }
  }
  if (options.projector) {
    const projector = options.projector.metadata;
    if (
      auxiliaryBytes !== null &&
      projector?.tensorFootprintComplete &&
      positiveInteger(projector.tensorDataBytes)
    )
      auxiliaryBytes += projector.tensorDataBytes;
    // Image/audio token count is input-dependent and cannot be derived from weights.
    auxiliaryBytes = null;
    auxiliaryRamBytes = auxiliaryVramBytes = null;
    auxiliaryReason +=
      " Projector weights are known when inspected; image/audio activation memory depends on the input and is not fully estimated.";
  }
  if (options.embeddedMtp || options.lora) {
    auxiliaryBytes = null;
    auxiliaryRamBytes = auxiliaryVramBytes = null;
    if (options.embeddedMtp) auxiliaryReason += " Built-in MTP weights are part of the model; extra speculative buffers are not fully estimated.";
    if (options.lora) auxiliaryReason += " The LoRA adapter's runtime allocation is not fully estimated.";
  }
  const splitCpuReserve =
    distribution &&
    distribution.gpuBytes > 0 &&
    distribution.gpuLayerIndices.length <
      (metadata?.blockCount || 0) - (metadata?.nextnPredictLayers || 0)
      ? runtimeReserveBytes
      : 0;
  const estimate =
    weightsBytes !== null &&
    kv.bytes !== null &&
    recurrentStateBytes !== null &&
    runtimeReserveBytes !== null &&
    auxiliaryBytes !== null
      ? weightsBytes +
        kv.bytes +
        recurrentStateBytes +
        runtimeReserveBytes +
        (splitCpuReserve || 0) +
        auxiliaryBytes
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
    runtimeReserveBytes:
      runtimeReserveBytes === null
        ? null
        : runtimeReserveBytes + (splitCpuReserve || 0),
    estimatedBytes,
    contextTokens,
    ramCapacityBytes: null,
    vramCapacityBytes: null,
    ramAvailableBytes: null,
    vramAvailableBytes: null,
    currentHeadroomInsufficient: null,
    placement: "unknown",
    weightsRamBytes: distribution?.cpuBytes ?? null,
    weightsVramBytes: distribution?.gpuBytes ?? null,
    placementReason: distribution?.reason,
    runtimeReserveReason,
    auxiliaryBytes,
    largestAllocationBytes: distribution
      ? Math.max(
          auxiliaryLargestAllocation,
          distribution.largestTensorBytes || 0,
          ...("layerAllocationBytes" in kv &&
          kv.layerAllocationBytes &&
          options.kvOffload !== false
            ? distribution.gpuLayerIndices.map(
                (index) => kv.layerAllocationBytes![index] || 0,
              )
            : [0]),
        ) || null
      : null,
  };
  if (file.compatibilityError)
    return {
      ...base,
      tone: "error",
      label: "Incompatible quantization",
      reason: file.compatibilityError,
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (file.unsupportedReason)
    return {
      ...base,
      label: file.splitIssue ? "Incomplete shard set" : "Import required",
      reason: file.unsupportedReason,
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (file.formatRole === "image")
    return {
      ...base,
      label: "Image generation model",
      reason: "This GGUF uses the image engine. Open the image download options to check its required files.",
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (file.architectureError)
    return {
      ...base,
      tone: "error",
      label: "Incompatible architecture",
      reason: file.architectureError,
      estimatedBytes: null,
      confidence: "incomplete",
    };
  if (file.role === "embedding")
    return {
      ...base,
      label: "Embedding model",
      reason:
        "This file is an embedding or encoder model. hChat and generative API profiles require a language model.",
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
  )}${splitCpuReserve ? ` plus ${gib(splitCpuReserve)} for the CPU compute backend` : ""}. ${runtimeReserveReason} ${auxiliaryReason} ${distribution?.reason || ""} `;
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
  // No weight layers on a GPU does not disable the scheduler's independent
  // host-operation offload. Only the explicit CPU device guarantees that.
  const primaryOperationsUncertain = gpuLayers === "0" && explicitBackend !== undefined && explicitBackend !== "cpu";
  const draftBackend = options.draft?.backend ?? explicitBackend;
  const draftOperationsUncertain = options.draft?.gpuLayers === "0" && draftBackend !== undefined && draftBackend !== "cpu";
  const operationsUncertain = primaryOperationsUncertain || draftOperationsUncertain;
  const cpuOnly = gpuLayers === "0" && auxiliaryVramBytes === 0 && !operationsUncertain;
  const gpuTotal =
    !sharedMemory &&
    !cpuOnly &&
    hardware.gpu?.memoryKind === "dedicated" &&
    positiveInteger(hardware.gpu.memoryTotalBytes)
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
  let ramEstimateBytes: number | null = null,
    vramEstimateBytes: number | null = null;
  if (
    estimatedBytes !== null &&
    distribution &&
    "layerBytes" in kv &&
    kv.layerBytes &&
    auxiliaryRamBytes !== null &&
    auxiliaryVramBytes !== null
  ) {
    const gpuIndices = new Set(distribution.gpuLayerIndices);
    const gpuState =
      options.kvOffload === false
        ? 0
        : kv.layerBytes.reduce(
            (sum, bytes, index) =>
              sum +
              (gpuIndices.has(index)
                ? bytes + (kv.stateLayerBytes?.[index] || 0)
                : 0),
            0,
          );
    const totalState = (kv.bytes || 0) + (recurrentStateBytes || 0);
    const reserveGpu = gpuLayers !== "0" ? runtimeReserveBytes! : 0;
    vramEstimateBytes =
      distribution.gpuBytes + gpuState + reserveGpu + auxiliaryVramBytes;
    ramEstimateBytes =
      distribution.cpuBytes +
      (totalState - gpuState) +
      (gpuLayers === "0" ? runtimeReserveBytes! : splitCpuReserve || 0) +
      auxiliaryRamBytes;
  }
  if (operationsUncertain) vramEstimateBytes = null;
  const metal =
    (options.backend === "metal" ||
      (!options.backend && hardware.os === "Darwin" && sharedMemory)) &&
    !cpuOnly;
  const allocationBudgetBytes =
    metal && positiveInteger(hardware.gpu?.allocationBudgetBytes)
      ? hardware.gpu.allocationBudgetBytes
      : null;
  const maxAllocationBytes =
    metal && positiveInteger(hardware.gpu?.maxAllocationBytes)
      ? hardware.gpu.maxAllocationBytes
      : null;
  const measured = {
    ...base,
    ramCapacityBytes: ram,
    ramEstimateBytes,
    vramEstimateBytes,
    allocationBudgetBytes,
    maxAllocationBytes,
    vramCapacityBytes: vram,
    ramAvailableBytes: ramAvailable,
    vramAvailableBytes: vramAvailable,
    currentHeadroomInsufficient:
      !sharedMemory && ramEstimateBytes !== null && vramEstimateBytes !== null
        ? ramAvailable === null || vramAvailable === null
          ? null
          : ramEstimateBytes > ramAvailable || vramEstimateBytes > vramAvailable
        : estimatedBytes === null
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
  }. Current usage includes loaded models. Loaded profiles and other applications may still need to release memory. `;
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
    const stateFailure = "failure" in kv ? kv.failure : undefined;
    const incompleteLabel = contextTokens === null
      ? contextSize === AUTO_CONTEXT ? "Auto context · fit on load" : "Context size not reported"
      : stateFailure === "layout" ? "State layout not modeled"
      : stateFailure === "settings" ? "Cache settings need review"
      : stateFailure === "metadata" ? "State metadata incomplete"
      : auxiliaryBytes === null ? "Auxiliary memory uncertain"
      : "Partial memory estimate";
    return {
      ...measured,
      tone: exceeds ? "error" : "warning",
      label: exceeds
        ? "Weights exceed memory capacity"
        : metadata
          ? incompleteLabel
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
  if (operationsUncertain)
    return {
      ...measured,
      tone: "warning",
      label: "GPU operation memory uncertain",
      confidence: "incomplete",
      reason: reason + " GPU layers is zero, but the selected accelerator can still execute operations on host tensors. GPU compute allocations are not estimated. Select the CPU-only device to disable accelerator use.",
    };
  if (
    options.draft &&
    (auxiliaryRamBytes === null || auxiliaryVramBytes === null)
  )
    return {
      ...measured,
      tone: "warning",
      label: "Draft allocation uncertain",
      reason:
        reason +
        " The draft's device/offload allocation is unknown; capacity fit cannot be confirmed.",
    };
  if (sharedMemory) {
    if (
      maxAllocationBytes !== null &&
      base.largestAllocationBytes! > maxAllocationBytes
    )
      return {
        ...measured,
        tone: "error",
        label: "Exceeds Metal buffer limit",
        reason:
          reason +
          ` The largest known tensor/cache allocation exceeds Metal's ${gib(maxAllocationBytes)} maximum buffer length.`,
      };
    const exceedsBudget =
      allocationBudgetBytes !== null &&
      vramEstimateBytes !== null &&
      vramEstimateBytes > allocationBudgetBytes;
    return {
      ...measured,
      tone:
        estimatedBytes > ram ? "error" : exceedsBudget ? "warning" : "warning",
      label:
        estimatedBytes > ram
          ? "Exceeds shared-memory capacity"
          : exceedsBudget
            ? "Above Metal recommended budget"
            : "Shared-memory estimate",
      reason:
        reason +
        ` CPU and GPU share one memory pool.${allocationBudgetBytes !== null ? ` Metal recommends keeping the GPU working set below ${gib(allocationBudgetBytes)}; this is a performance guideline, not a physical memory limit or an allocation guarantee.` : " The GPU allocation budget is not measured, so GPU fit is not confirmed."}`,
    };
  }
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
  if (
    gpuLayers !== "all" &&
    distribution &&
    ramEstimateBytes !== null &&
    vramEstimateBytes !== null
  )
    return {
      ...measured,
      tone:
        ramEstimateBytes > ram || vramEstimateBytes > vram
          ? "warning"
          : "success",
      label:
        ramEstimateBytes > ram || vramEstimateBytes > vram
          ? "Reduce GPU offload or context"
          : "Fits split allocation · estimate",
      reason:
        reason +
        ` Planned placement: ${gib(ramEstimateBytes)} RAM and ${gib(vramEstimateBytes)} VRAM, including configured cache placement. Backend allocation overhead remains estimated.`,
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
  if (
    (vramEstimateBytes ?? estimatedBytes) <= vram &&
    (ramEstimateBytes ?? GiB) <= ram &&
    ram >= GiB
  )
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
