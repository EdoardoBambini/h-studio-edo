import { describe, it, expect } from "vitest";
import { cacheRowBytes, estimateCache, weightPlacement } from "./modelMemory";
import { modelFit, type FitHardware } from "./discovery";
import type { ModelMemoryMetadata } from "./types";
import catalog from "./fixtures/gguf-cache-catalog.json";
import runtimeArchitectures from "./llamaRuntimeArchitectures.json";
import runtimeLock from "../../runtime.lock.json";
const G = 1024 ** 3;
const base: ModelMemoryMetadata = {
  architecture: "llama",
  blockCount: 4,
  embeddingLength: 4096,
  attentionHeadCount: 32,
  attentionHeadCountKv: 8,
  attentionKeyLength: 128,
  attentionValueLength: 128,
  contextLength: 131072,
  tensorDataBytes: null,
  slidingWindow: null,
  hasRecurrentState: false,
  hasPerLayerAttention: false,
};
const weights: ModelMemoryMetadata = {
  ...base,
  blockCount: 3,
  tensorDataBytes: 13.5 * G,
  tensorLayerBytes: [2 * G, 4 * G, 6 * G],
  tensorLayerMaxBytes: [G, 2 * G, 3 * G],
  tensorInputBytes: G,
  tensorInputEmbeddingBytes: G,
  tensorOutputBytes: 0.25 * G,
  tensorOutputProjectionBytes: 0,
  tensorOutputMaxBytes: 0.25 * G,
  tensorOtherBytes: 0.25 * G,
  largestTensorBytes: 3 * G,
  outputEmbeddingTied: true,
  tensorFootprintComplete: true,
};
const hardware: FitHardware = {
  os: "Linux",
  memoryTopology: "dedicated",
  memoryTotalBytes: 64 * G,
  memoryUsedBytes: 8 * G,
  gpu: {
    memoryKind: "dedicated",
    memoryTotalBytes: 24 * G,
    memoryUsedBytes: G,
  },
};
describe("pinned runtime memory layouts", () => {
  it("uses the architecture table of the bundled runtime", () => {
    expect(runtimeArchitectures.commit).toBe(runtimeLock.commit);
    expect(estimateCache({...base, architecture: "unrecognized-layout"}, 8192).failure).toBe("layout");
    expect(estimateCache({...base, architecture: "clip"}, 8192).failure).toBe("layout");
    expect(estimateCache({...base, architecture: "gptj"}, 8192).failure).toBe("layout");
  });
  // Bounded Hugging Face GGUF prefixes parsed with hStudio's GGUF reader.
  // The immutable revisions were measured with the pinned llama.cpp no-alloc
  // fitter on CPU, Flash Attention off, batch 512 and micro-batch 256.
  it.each(catalog)("matches the native cache and state for $repo", ({metadata, contextMiB}) => {
    for (const [context, native] of Object.entries(contextMiB)) {
      const estimate = estimateCache(metadata, Number(context), {flashAttention: "off"});
      expect(estimate.bytes, estimate.reason).not.toBeNull();
      expect(estimate.stateBytes, estimate.reason).not.toBeNull();
      expect(Math.floor((estimate.bytes! + estimate.stateBytes!) / 1024 ** 2)).toBe(native);
    }
  });
  it("counts QSA's pooled key cache and the recurrent PLE row", () => {
    const metadata = catalog.find(({metadata}) => metadata.architecture === "qwen4exp")!.metadata;
    const estimate = estimateCache(metadata, 8192);
    expect(estimate.bytes).toBe(240 * 1024 ** 2);
    expect(estimate.stateBytes).toBe(118038528);
    const unpooled = estimateCache({...metadata, attentionCompressionRatios: null, hasPerLayerAttention: false}, 8192);
    expect(unpooled.bytes).toBe(216 * 1024 ** 2);
    expect(unpooled.stateBytes).toBe(estimate.stateBytes);
    expect(estimateCache({...metadata, attentionCompressionRatios: [0, 4, 8]}, 8192).failure).toBe("metadata");
    expect(estimateCache({...metadata, pleLayers: [3]}, 8192).failure).toBe("metadata");
  });
  it("matches V4.1 compressed-cache mirroring on a partial Metal offload", () => {
    const metadata = catalog.find(({repo}) => repo.includes("DeepSeek-V4.1"))!.metadata;
    // Pinned llama-server no-alloc measurement with Metal, 20 GPU layers
    // including the output layer, 8k context and one sequence.
    const gpuLayers = Array.from({length: 19}, (_, layer) => layer + 21);
    const split = estimateCache(metadata, 8192, {
      backend: "metal", flashAttention: "off", cacheGpuLayerIndices: gpuLayers,
    });
    const gpu = gpuLayers.reduce((sum, layer) => sum + split.layerBytes![layer] + split.stateLayerBytes![layer], 0);
    expect(gpu).toBe(20447232);
    expect(split.bytes! + split.stateBytes! - gpu).toBe(37253120);
    const automatic = estimateCache(metadata, 8192, {backend: "metal", cacheGpuLayerIndices: null});
    expect(automatic.bytes!).toBeGreaterThan(split.bytes!);
    expect(automatic.reason).toContain("Upper bound");
    expect(estimateCache({...metadata, attentionKvSourceLayers: []}, 8192).bytes).toBeNull();
    expect(estimateCache({...metadata, attentionIndexerSourceLayers: [2]}, 8192).bytes).toBeNull();
  });
  it("follows the runtime's special handling of Phi-3 and noncausal LFM decision models", () => {
    const reference = estimateCache(base, 8192);
    expect(estimateCache({...base, architecture: "phi3", slidingWindow: 2048}, 8192).bytes).toBe(reference.bytes);
    for (const architecture of ["lfm2", "lfm3"]) {
      const decision = estimateCache({...base, architecture, causalAttention: false, decisionBlockCount: 2}, 8192);
      expect(decision.bytes).toBe(0);
      expect(decision.stateBytes).toBe(0);
    }
  });
  it("bounds malformed layer counts before allocating per-layer arrays", () => {
    expect(
      estimateCache({ ...base, blockCount: 2 ** 40 }, 8192).bytes,
    ).toBeNull();
  });
  it("calculates actual quantized cache row sizes instead of fractional bytes per value", () => {
    expect(cacheRowBytes(1024, "q8_0")).toBe(1088);
    expect(cacheRowBytes(1024, "q4_0")).toBe(576);
    expect(cacheRowBytes(1000, "q4_0")).toBeNull();
    const f16 = estimateCache(base, 8192, { flashAttention: "on" }),
      q8 = estimateCache(base, 8192, {
        flashAttention: "on",
        cacheTypeK: "q8_0",
        cacheTypeV: "q8_0",
      });
    expect(q8.bytes).toBe((f16.bytes! * 34) / 64);
    expect(
      estimateCache(base, 8192, { flashAttention: "off", cacheTypeV: "q8_0" })
        .bytes,
    ).toBeNull();
    expect(
      estimateCache(base, 8192, { flashAttention: "auto", cacheTypeV: "q8_0" })
        .bytes,
    ).toBeNull();
  });
  it("uses per-layer head arrays and native maximum-V padding when FA is off", () => {
    const metadata = {
      ...base,
      hasPerLayerAttention: true,
      attentionHeadCounts: [32, 32, 32, 32],
      attentionHeadCountsKv: [8, 4, 0, 8],
    };
    const fa = estimateCache(metadata, 8192, { flashAttention: "on" });
    const ordinary = estimateCache(metadata, 8192, { flashAttention: "off" });
    expect(fa.layerBytes?.[2]).toBe(0);
    expect(ordinary.bytes!).toBeGreaterThan(fa.bytes!);
    expect(
      estimateCache({ ...metadata, attentionHeadCountsKv: [8, 4] }, 8192).bytes,
    ).toBeNull();
  });
  it("allocates sliding windows plus micro-batch for Gemma, not full-context for every layer", () => {
    const metadata = { ...base, architecture: "gemma2", slidingWindow: 4096 };
    const cache = estimateCache(metadata, 32768, {
      microBatchSize: 256,
      flashAttention: "on",
    });
    const row = 8 * 128 * 2 * 2;
    expect(cache.layerBytes).toEqual([
      4352 * row,
      32768 * row,
      4352 * row,
      32768 * row,
    ]);
    expect(estimateCache(metadata, 32768, { swaFull: true }).bytes).toBe(
      32768 * row * 4,
    );
    expect(
      estimateCache(metadata, 32768, { microBatchSize: 1024 }).bytes,
    ).toBeGreaterThan(cache.bytes!);
    expect(
      estimateCache({ ...metadata, slidingWindow: null }, 32768, {
        flashAttention: "on",
      }).bytes,
    ).toBe(cache.bytes);
  });
  it("keeps Cohere2MoE's dense-first pattern distinct from Cohere2", () => {
    const metadata = {
      ...base,
      architecture: "cohere2moe",
      slidingWindow: 4096,
    };
    const cache = estimateCache(metadata, 32768, { flashAttention: "on" });
    expect(cache.layerBytes?.[0]).toBeGreaterThan(cache.layerBytes?.[1] || 0);
    const cohere = estimateCache(
      { ...metadata, architecture: "cohere2" },
      32768,
      { flashAttention: "on" },
    );
    expect(cohere.layerBytes?.[0]).toBeLessThan(cohere.layerBytes?.[3] || 0);
  });
  it("counts compressed MLA K only with explicit DeepSeek dimensions", () => {
    const metadata = {
      ...base,
      architecture: "deepseek2",
      attentionHeadCount: 64,
      attentionHeadCountKv: 1,
      attentionKeyLength: 576,
      attentionValueLength: 512,
      attentionKvLoraRank: 512,
      ropeDimensionCount: 64,
      attentionKeyLengthMla: 192,
      attentionValueLengthMla: 128,
    };
    const cache = estimateCache(metadata, 8192);
    expect(cache.bytes).toBe(8192 * 576 * 2 * 4);
    expect(cache.reason).toContain("K-only");
    expect(
      estimateCache({ ...metadata, attentionKeyLength: 512 }, 8192).bytes,
    ).toBeNull();
  });
  it("does not duplicate Gemma4 shared cache layers", () => {
    const metadata = {
      ...base,
      architecture: "gemma4",
      slidingWindow: 4096,
      slidingWindowPattern: [true, false, true, false],
      attentionSharedKvLayers: 2,
    };
    const cache = estimateCache(metadata, 8192, { flashAttention: "on" });
    expect(cache.layerBytes?.slice(2)).toEqual([0, 0]);
    const varying = { ...metadata, attentionHeadCountsKv: [4, 4, 8, 8] };
    expect(
      estimateCache(varying, 8192, { flashAttention: "off" }).bytes!,
    ).toBeGreaterThan(
      estimateCache(varying, 8192, { flashAttention: "on" }).bytes!,
    );
  });
});
describe("encoded tensor placement and device budgets", () => {
  it("uses actual nonuniform layer bytes and the pinned output-first GPU tail", () => {
    const full = weightPlacement(weights, "all")!;
    expect(full.cpuBytes).toBe(1.25 * G);
    expect(full.gpuBytes).toBe(13.25 * G);
    const partial = weightPlacement(weights, "2")!;
    expect(partial.gpuLayerIndices).toEqual([2]);
    expect(partial.gpuBytes).toBe(7.25 * G);
    expect(partial.cpuBytes).toBe(7.25 * G);
    expect(weightPlacement(weights, "1")!.gpuLayerIndices).toEqual([]);
    expect(weightPlacement(weights, "1")!.gpuBytes).toBe(1.25 * G);
    expect(weightPlacement(weights, "0")!.cpuBytes).toBe(13.5 * G);
    expect(weightPlacement(weights, "0")!.gpuBytes).toBe(0);
    expect(weightPlacement(weights, "auto")).toBeNull();
  });
  it("excludes inactive MTP weights while preserving their native offload indices", () => {
    const metadata = {
      ...weights,
      blockCount: 4,
      nextnPredictLayers: 1,
      tensorDataBytes: 13.5 * G + 1024 ** 2,
      tensorLayerBytes: [2 * G, 4 * G, 6 * G, 1024 ** 2],
      tensorLayerMaxBytes: [G, 2 * G, 3 * G, 1024 ** 2],
    };
    // Use integral tensor bytes as GGUF does, avoiding decimal GiB roundoff.
    metadata.tensorDataBytes =
      metadata.tensorLayerBytes.reduce((a, b) => a + b, 0) + 1.5 * G;
    expect(weightPlacement(metadata, "2")?.gpuLayerIndices).toEqual([]);
    expect(
      weightPlacement(metadata, "all")!.cpuBytes +
        weightPlacement(metadata, "all")!.gpuBytes,
    ).toBe(14.5 * G);
  });
  it("deduplicates tied Metal mmap aliases only for the known shared mapping path", () => {
    const metal = weightPlacement(weights, "all", {
      backend: "metal",
      unifiedMemory: true,
      useMmap: true,
    })!;
    expect(metal.sharedAliasBytes).toBe(G);
    expect(
      weightPlacement(weights, "all", {
        backend: "metal",
        unifiedMemory: true,
        useMmap: false,
      })!.sharedAliasBytes,
    ).toBe(0);
    expect(
      weightPlacement(weights, "all", {
        backend: "cuda",
        unifiedMemory: true,
        useMmap: true,
      })!.sharedAliasBytes,
    ).toBe(0);
  });
  it("shows a useful split estimate once tensor layout is known", () => {
    const fit = modelFit(
      { sizeBytes: 14 * G, isAuxiliary: false },
      hardware,
      8192,
      "2",
      weights,
      { backend: "cuda", flashAttention: "on" },
    );
    expect(fit.weightsSource).toBe("tensor-data");
    expect(fit.ramEstimateBytes).toBeGreaterThan(7.25 * G);
    expect(fit.vramEstimateBytes).toBeGreaterThan(7.25 * G);
    expect(fit.label).toBe("Fits split allocation · estimate");
    expect(fit.placementReason).toContain("1/3 decoder layers");
  });
  it("treats Metal recommended working set as a guideline and max buffer as a limit", () => {
    const mac = {
      ...hardware,
      os: "Darwin",
      memoryTopology: "unified" as const,
      gpu: {
        ...hardware.gpu!,
        memoryKind: "unified" as const,
        allocationBudgetBytes: 8 * G,
        maxAllocationBytes: 4 * G,
      },
    };
    const fit = modelFit(
      { sizeBytes: 14 * G, isAuxiliary: false },
      mac,
      8192,
      "all",
      weights,
      { backend: "metal", flashAttention: "on" },
    );
    expect(fit.label).toBe("Above Metal recommended budget");
    expect(fit.reason).toContain("performance guideline");
    expect(
      modelFit(
        { sizeBytes: 14 * G, isAuxiliary: false },
        { ...mac, gpu: { ...mac.gpu, maxAllocationBytes: 2 * G } },
        8192,
        "all",
        weights,
        { backend: "metal" },
      ).label,
    ).toBe("Exceeds Metal buffer limit");
    expect(
      modelFit(
        { sizeBytes: 14 * G, isAuxiliary: false },
        mac,
        8192,
        "0",
        weights,
        { backend: "cpu" },
      ).allocationBudgetBytes,
    ).toBeNull();
  });
  it("makes backend graph allowance respond to context, FA and batch without claiming measured scratch memory", () => {
    const large = {
      ...weights,
      attentionHeadCount: 256,
      attentionHeadCountKv: 8,
    };
    const off = modelFit(
      { sizeBytes: 14 * G, isAuxiliary: false },
      hardware,
      32768,
      "all",
      large,
      { flashAttention: "off", microBatchSize: 512, batchSize: 512 },
    );
    const on = modelFit(
      { sizeBytes: 14 * G, isAuxiliary: false },
      hardware,
      32768,
      "all",
      large,
      { flashAttention: "on", microBatchSize: 512, batchSize: 512 },
    );
    expect(off.runtimeReserveBytes!).toBeGreaterThan(on.runtimeReserveBytes!);
    expect(off.runtimeReserveReason).toContain("unmeasured");
  });
  it("includes an ordinary draft in its actual pool and never invents automatic offload", () => {
    const file = { sizeBytes: 14 * G, isAuxiliary: false };
    const gpu = modelFit(file, hardware, 8192, "all", weights, {
      backend: "cuda",
      flashAttention: "on",
      draft: { metadata: weights, gpuLayers: "all", mode: "draft-simple" },
    });
    const cpu = modelFit(file, hardware, 8192, "all", weights, {
      backend: "cuda",
      flashAttention: "on",
      draft: { metadata: weights, backend: "cpu", gpuLayers: "0", mode: "draft-simple" },
    });
    expect(gpu.vramEstimateBytes!).toBeGreaterThan(24 * G);
    expect(gpu.tone).not.toBe("success");
    expect(cpu.vramEstimateBytes!).toBeLessThan(24 * G);
    expect(cpu.ramEstimateBytes!).toBeGreaterThan(gpu.ramEstimateBytes!);
    expect(cpu.tone).toBe("success");
    expect(
      modelFit(file, hardware, 8192, "all", weights, {
        draft: { metadata: weights },
      }).label,
    ).toBe("Draft allocation uncertain");
    expect(
      modelFit(file, hardware, 8192, "all", weights, {
        draft: { metadata: weights, gpuLayers: "all", mode: "draft-mtp" },
      }).estimatedBytes,
    ).toBeNull();
  });
});
