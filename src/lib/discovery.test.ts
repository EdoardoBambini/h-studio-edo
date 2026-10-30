import { describe, expect, it } from "vitest";
import {
  estimateKvCache,
  hybridLayout,
  downloadAvailability,
  LatestRequest,
  mergeRepositories,
  modelFit,
  quantization,
  type FitHardware,
} from "./discovery";
import type { HubModel, ModelMemoryMetadata } from "./types";
const G = 1024 ** 3;
const file = (size: number) => ({ sizeBytes: size * G, isAuxiliary: false });
const desktop: FitHardware = {
  os: "Linux",
  memoryTopology: "dedicated",
  memoryTotalBytes: 64 * G,
  memoryUsedBytes: 12 * G,
  gpu: { memoryKind: "dedicated", memoryTotalBytes: 24 * G, memoryUsedBytes: G },
};
const llama: ModelMemoryMetadata = {
  architecture: "llama",
  blockCount: 32,
  embeddingLength: 4096,
  attentionHeadCount: 32,
  attentionHeadCountKv: 8,
  attentionKeyLength: null,
  attentionValueLength: null,
  contextLength: 131072,
  tensorDataBytes: null,
  slidingWindow: null,
  hasRecurrentState: false,
  hasPerLayerAttention: false,
};
describe("metadata-based memory guidance", () => {
  it("estimates the full declared context for the model-maximum policy", () => {
    const fit = modelFit(file(17), desktop, 0, "all", llama);
    expect(fit.contextTokens).toBe(131072);
    expect(fit.kvCacheBytes).toBe(16 * G);
    const missing = modelFit(file(17), desktop, 0, "all", null);
    expect(missing.contextTokens).toBeNull();
    expect(missing.kvCacheBytes).toBeNull();
    expect(missing.kvCacheReason).toContain("model maximum");
    expect(modelFit(file(17), desktop, 8192, "all", llama).contextTokens).toBe(8192);
  });
  it("keeps disk size separate from a runtime estimate when KV metadata is missing", () => {
    const fit = modelFit(file(17), desktop, 32768);
    expect(fit.diskBytes).toBe(17 * G);
    expect(fit.weightsSource).toBe("file-proxy");
    expect(fit.kvCacheBytes).toBeNull();
    expect(fit.estimatedBytes).toBeNull();
    expect(fit.label).toBe("GPU candidate · checking context");
    expect(fit.tone).toBe("warning");
    expect(fit.reason).toContain("not measured RAM");
  });
  it("calculates GQA KV cache from actual attention dimensions and context", () => {
    expect(estimateKvCache(llama, 32768).bytes).toBe(4 * G);
    expect(estimateKvCache(llama, 65536).bytes).toBe(8 * G);
    expect(
      estimateKvCache({ ...llama, attentionHeadCountKv: 32 }, 32768).bytes,
    ).toBe(16 * G);
    expect(
      estimateKvCache(
        { ...llama, attentionKeyLength: 64, attentionValueLength: 128 },
        32768,
      ).bytes,
    ).toBe(3 * G);
    expect(estimateKvCache(llama, 257).paddedTokens).toBe(512);
    expect(
      estimateKvCache({ ...llama, attentionHeadCountKv: null }, 32768).bytes,
    ).toBe(16 * G);
    expect(
      estimateKvCache({ ...llama, attentionHeadCountKv: 0 }, 32768).bytes,
    ).toBeNull();
  });
  it("includes weights, KV cache and a disclosed buffer reserve before judging capacity", () => {
    const fit = modelFit(file(17), desktop, 32768, "all", llama);
    expect(fit.kvCacheBytes).toBe(4 * G);
    expect(fit.runtimeReserveBytes).toBe(Math.ceil((1.7 + 0.2) * G));
    expect(fit.estimatedBytes).toBe(21 * G + fit.runtimeReserveBytes!);
    expect(fit.label).toBe("Reduce GPU offload or context");
    expect(modelFit(file(16), desktop, 32768, "all", llama).label).toBe(
      "Fits GPU capacity · estimate",
    );
    expect(modelFit(file(16), desktop, 131072, "all", llama).tone).toBe(
      "warning",
    );
  });
  it("distinguishes total capacity from current pressure caused by a resident model", () => {
    const free = modelFit(file(15), desktop, 32768, "all", llama);
    const busy = modelFit(
      file(15),
      {
        ...desktop,
        gpu: { memoryKind: "dedicated", memoryTotalBytes: 24 * G, memoryUsedBytes: 23 * G },
      },
      32768,
      "all",
      llama,
    );
    expect(busy.label).toBe(free.label);
    expect(busy.vramCapacityBytes).toBe(free.vramCapacityBytes);
    expect(free.currentHeadroomInsufficient).toBe(false);
    expect(busy.currentHeadroomInsufficient).toBe(true);
    expect(busy.reason).toContain("router unloads its previous primary model");
    expect(busy.vramAvailableBytes).toBe(0);
  });
  it("does not manufacture KV estimates for hybrid, MLA, sliding-window or per-layer layouts", () => {
    for (const metadata of [
      { ...llama, architecture: "qwen35" },
      { ...llama, architecture: "deepseek2" },
      { ...llama, hasRecurrentState: true },
      { ...llama, hasPerLayerAttention: true },
      { ...llama, slidingWindow: 4096 },
    ]) {
      const fit = modelFit(file(2), desktop, 32768, "all", metadata);
      expect(fit.kvCacheBytes).toBeNull();
      expect(fit.estimatedBytes).toBeNull();
      expect(fit.tone).toBe("warning");
    }
  });
  it("counts shared Apple memory once and does not claim to know the Metal limit", () => {
    const mac = {
      ...desktop,
      os: "Darwin",
      memoryTopology: "unified" as const,
      memoryTotalBytes: 16 * G,
      memoryUsedBytes: 4 * G,
    };
    expect(modelFit(file(16), mac, 32768, "all", llama).tone).toBe("error");
    const fit = modelFit(file(2), mac, 32768, "all", llama);
    expect(fit.label).toBe("Shared-memory estimate");
    expect(fit.vramCapacityBytes).toBeNull();
    expect(fit.reason).toContain("GPU allocation budget is not measured");
  });
  it("uses native unified topology on every OS without counting firmware VRAM twice", () => {
    for (const os of ["Windows", "Linux", "Darwin"]) {
      const hardware: FitHardware = {
        ...desktop, os, memoryTopology: "unified", memoryTotalBytes: 16 * G,
        gpu: {memoryKind: "unified", memoryTotalBytes: 2 * G, memoryUsedBytes: G},
      };
      const fit = modelFit(file(2), hardware, 32768, "all", llama);
      expect(fit.placement).toBe("shared");
      expect(fit.vramCapacityBytes).toBeNull();
      expect(fit.label).toBe("Shared-memory estimate");
      expect(modelFit(file(16), hardware, 32768, "all", llama).tone).toBe("error");
    }
    expect(modelFit(file(2), {...desktop, os: "Darwin"}, 32768, "all", llama).placement).toBe("gpu");
    expect(modelFit(file(2), {...desktop, memoryTopology: "unknown", gpu: {...desktop.gpu!, memoryKind: "unknown"}}, 32768, "all", llama).label).toBe("GPU memory unavailable");
  });
  it("requires an explicit placement choice and never treats RAM as an automatic GPU fallback", () => {
    expect(modelFit(file(17), desktop, 32768, "0", llama).label).toBe(
      "Fits RAM capacity · estimate",
    );
    expect(modelFit(file(17), desktop, 32768, "20", llama).label).toBe(
      "Split allocation uncertain",
    );
    expect(modelFit(file(17), desktop, 32768, "auto", llama).tone).toBe(
      "warning",
    );
    expect(
      modelFit(file(17), { ...desktop, gpu: null }, 32768, "all", llama).label,
    ).toBe("GPU memory unavailable");
    expect(modelFit(file(100), desktop, 32768, "all", llama).tone).toBe(
      "error",
    );
  });
  it("keeps all encoded MoE weights in the estimate and warns about unsupported context", () => {
    const fit = modelFit(file(40), desktop, 32768, "all", {
      ...llama,
      architecture: "qwen3moe",
    });
    expect(fit.weightsBytes).toBe(40 * G);
    expect(fit.estimatedBytes!).toBeGreaterThan(44 * G);
    expect(
      modelFit(file(2), desktop, 16384, "all", {
        ...llama,
        contextLength: 8192,
      }).label,
    ).toBe("Context exceeds model metadata");
  });
  it("fails closed for malformed dimensions, missing inputs and numeric overflow", () => {
    for (const metadata of [
      { ...llama, attentionHeadCountKv: 7 },
      { ...llama, embeddingLength: 4097 },
      { ...llama, blockCount: null },
      {
        ...llama,
        attentionKeyLength: Number.MAX_SAFE_INTEGER,
        attentionValueLength: 1,
      },
    ])
      expect(estimateKvCache(metadata, 32768).bytes).toBeNull();
    for (const context of [NaN, -1, 0, 1.5, 2147483648])
      expect(estimateKvCache(llama, context).bytes).toBeNull();
    expect(modelFit(file(1), null, 32768).tone).toBe("neutral");
    expect(
      modelFit({ sizeBytes: null, isAuxiliary: false }, desktop, 32768).tone,
    ).toBe("neutral");
    expect(
      modelFit(file(1), desktop, 32768, "all", {
        ...llama,
        tensorDataBytes: 2 * G,
      }).weightsSource,
    ).toBe("file-proxy");
  });
  it("does not predict standalone fit for drafts or individual split shards", () => {
    expect(
      modelFit({ ...file(1), isAuxiliary: true }, desktop, 32768, "all", llama)
        .estimatedBytes,
    ).toBeNull();
    expect(
      modelFit(
        { ...file(1), unsupportedReason: "Import complete shards" },
        desktop,
        32768,
        "all",
        llama,
      ).label,
    ).toBe("Import required");
    expect(quantization("Qwen3-4B-Q4_K_M.gguf")).toBe("Q4_K_M");
    expect(quantization("Qwen3-4B.gguf")).toBeNull();
  });
});
describe("progressive catalog requests", () => {
  it("invalidates old search and pagination work immediately when the input changes", async () => {
    const latest = new LatestRequest();
    const old = latest.begin();
    const fresh = latest.begin();
    const results: string[] = [];
    await Promise.all([
      Promise.resolve().then(() => {
        if (!fresh.aborted) results.push("new query");
      }),
      Promise.resolve().then(() => {
        if (!old.aborted) results.push("old page");
      }),
    ]);
    expect(results).toEqual(["new query"]);
    latest.cancel();
    expect(fresh.aborted).toBe(true);
  });
  it("preserves result order and deduplicates overlapping pages", () => {
    const model = (id: string) =>
      ({
        id,
        downloads: 0,
        likes: 0,
        tags: [],
        lastModified: null,
      }) as HubModel;
    expect(
      mergeRepositories(
        [model("a"), model("b")],
        [model("b"), model("c"), model("c")],
      ).map((m) => m.id),
    ).toEqual(["a", "b", "c"]);
  });
});

describe("Qwen hybrid memory from GGUF metadata", () => {
  const qwen: ModelMemoryMetadata = {
    ...llama,
    architecture: "qwen35",
    blockCount: 64,
    embeddingLength: 5120,
    attentionHeadCount: 24,
    attentionHeadCountKv: 4,
    attentionKeyLength: 256,
    attentionValueLength: 256,
    hasRecurrentState: true,
    fullAttentionInterval: 4,
    recurrentLayers: Array.from({ length: 64 }, (_, i) => (i + 1) % 4 !== 0),
    ssmConvKernel: 4,
    ssmInnerSize: 6144,
    ssmStateSize: 128,
    ssmGroupCount: 16,
  };
  it("counts only 16 attention layers, and f32 state for 48 recurrent layers", () => {
    expect(estimateKvCache(qwen, 32768).bytes).toBe(2 * G);
    expect(hybridLayout(qwen)).toEqual({
      attentionLayers: 16,
      stateBytes: 156893184,
    });
    const fit = modelFit(file(18), desktop, 32768, "all", qwen);
    expect(fit.recurrentStateBytes).toBe(156893184);
    expect(fit.estimatedBytes).toBe(
      20 * G + 156893184 + fit.runtimeReserveBytes!,
    );
    expect(estimateKvCache(qwen, 65536).bytes).toBe(4 * G);
  });
  it("excludes the MTP prediction block and follows the native four-layer fallback", () => {
    const heretic = {
      ...qwen,
      architecture: "qwen35moe",
      blockCount: 41,
      nextnPredictLayers: 1,
      recurrentLayers: null,
      fullAttentionInterval: null,
      attentionHeadCount: 16,
      attentionHeadCountKv: 2,
      ssmInnerSize: 4096,
    };
    expect(hybridLayout(heretic)).toEqual({
      attentionLayers: 10,
      stateBytes: 65863680,
    });
    expect(estimateKvCache(heretic, 32768).bytes).toBe(671088640);
    expect(
      estimateKvCache({ ...heretic, recurrentLayers: [true] }, 32768).bytes,
    ).toBeNull();
    expect(
      estimateKvCache({ ...heretic, ssmStateSize: null }, 32768).bytes,
    ).toBeNull();
  });
});

describe("download availability", () => {
  const f = {
    name: "model.gguf",
    sizeBytes: 24,
    sha256: "a".repeat(64),
    revision: "b".repeat(40),
    isAuxiliary: false,
  };
  it("blocks known local files and distinguishes provenance from a name/size match", () => {
    expect(
      downloadAvailability(
        "org/repo",
        { ...f, localPath: "/models/model.gguf", localMatch: "receipt" },
        [],
      ),
    ).toMatchObject({ blocked: true, label: "Downloaded" });
    expect(
      downloadAvailability(
        "org/repo",
        { ...f, localPath: "/models/model.gguf", localMatch: "name-size" },
        [],
      ),
    ).toMatchObject({ blocked: true, label: "Found locally" });
    expect(downloadAvailability("org/repo", f, []).blocked).toBe(false);
  });
});
