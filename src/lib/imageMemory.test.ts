import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./bridge";
import { estimateImageMemory } from "./imageMemory";

const MiB = 1024 ** 2;
const GiB = 1024 ** 3;
const sd15 = {
  family: "Stable Diffusion 1",
  width: 512,
  height: 512,
  sizeBytes: 1566768416,
  components: [{sizeBytes: 1566768416}],
};
const modular = {
  family: "FLUX.1", width: 1024, height: 1024, completeCheckpoint: false, sizeBytes: 5 * GiB,
  components: [{sizeBytes: 4 * GiB}, {sizeBytes: GiB}],
};
const desktop = {
  os: "Linux", memoryTopology: "dedicated" as const,
  memoryTotalBytes: 32 * GiB, memoryUsedBytes: 8 * GiB,
  gpu: {memoryKind: "dedicated" as const, memoryTotalBytes: 16 * GiB, memoryUsedBytes: 2 * GiB},
};

describe("image download memory estimate", () => {
  it("uses a size proxy and a resolution-specific allowance measured on the pinned image engine", () => {
    // SHA-verified SD1.5 Q4_0 on the pinned Metal engine, one image,
    // default batched CFG and automatic Flash Attention. Backend graph peaks
    // were 1664 MiB at 512² and 5357.97 MiB at 768².
    const small = estimateImageMemory(sd15);
    const medium = estimateImageMemory(sd15, {resolution: {width: 768, height: 768}});
    expect(small.diskBytes).toBe(sd15.sizeBytes);
    expect(small.weightsBytes).toBe(sd15.sizeBytes);
    expect(small.weightsSource).toBe("file-proxy");
    expect(small.admissionBytes).toBe(sd15.sizeBytes + 1536 * MiB);
    expect(small.workspaceBytes).toBe(1664 * MiB);
    expect(medium.workspaceBytes).toBeGreaterThanOrEqual(5357.97 * MiB);
    expect(medium.estimatedBytes).toBeGreaterThan(small.estimatedBytes!);
    expect(medium.admissionBytes).toBe(small.admissionBytes);
  });

  it("uses encoded sizes when present and preserves the native admission floor", () => {
    const actual = estimateImageMemory({...modular, components: [
      {sizeBytes: 4 * GiB, tensorDataBytes: 3 * GiB},
      {sizeBytes: GiB, tensorDataBytes: GiB},
    ]});
    expect(actual.weightsSource).toBe("tensor-data");
    expect(actual.weightsBytes).toBe(4 * GiB);
    expect(actual.workspaceBytes).toBe(2 * GiB);
    expect(actual.admissionBytes).toBe(12 * GiB);
    expect(actual.estimatedBytes).toBe(12 * GiB);
    expect(estimateImageMemory({...modular, components: [
      {sizeBytes: 4 * GiB, tensorDataBytes: 5 * GiB},
      {sizeBytes: GiB, tensorDataBytes: GiB},
    ]}).weightsSource).toBe("file-proxy");
  });

  it("does not claim a fit for unverified package sizes or absent runtime data", () => {
    for (const model of [
      {...sd15, components: []}, {...sd15, sizeBytes: null}, {...sd15, reason: "Choose a VAE"},
      {...sd15, components: [{sizeBytes: sd15.sizeBytes - 1}]},
    ]) {
      expect(estimateImageMemory(model, {hardware: desktop}).estimatedBytes).toBeNull();
    }
    const missing = estimateImageMemory(sd15, {hardware: desktop, backends: [], protection: DEFAULT_SETTINGS});
    expect(missing.tone).toBe("neutral");
    expect(missing.placement).toBe("unknown");
    expect(missing.estimatedBytes).toBeGreaterThan(0);
    expect(estimateImageMemory({...sd15, width: undefined, height: null}).width).toBeNull();
    expect(estimateImageMemory(sd15, {resolution: {width: 401, height: 765}}).width).toBe(512);
  });

  it("compares native memory policy, host staging and a verified dedicated Vulkan pool", () => {
    const options = {hardware: desktop, backends: ["cpu", "vulkan"] as const, protection: DEFAULT_SETTINGS};
    const Vulkan = estimateImageMemory(modular, {...options, vulkanDeviceCount: 1});
    expect(Vulkan.placement).toBe("gpu");
    expect(Vulkan.vramCapacityBytes).toBe(15 * GiB);
    expect(Vulkan.vramAvailableBytes).toBe(13 * GiB);
    const ambiguous = estimateImageMemory(modular, {...options, vulkanDeviceCount: 2});
    expect(ambiguous.placement).toBe("cpu");
    expect(ambiguous.vramCapacityBytes).toBeNull();
    const limited = estimateImageMemory(modular, {...options, vulkanDeviceCount: 1,
      protection: {...DEFAULT_SETTINGS, memoryProtectionMode: "custom", runnerMemoryLimitMib: 4096}});
    expect(limited.label).toBe("Exceeds image load budget");
    const cpuOnly = estimateImageMemory(modular, {...options, device: "none", vulkanDeviceCount: 1});
    expect(cpuOnly.placement).toBe("cpu");
    expect(cpuOnly.vramCapacityBytes).toBeNull();
  });

  it("uses the separate Vulkan working set for large component packages", () => {
    const qwen = {
      family: "Qwen Image 2.1", width: 1024, height: 1024, completeCheckpoint: false,
      sizeBytes: 17_283_091_112,
      components: [7_256_783_064, 9_350_798_360, 675_509_688].map(sizeBytes => ({sizeBytes})),
    };
    const result = estimateImageMemory(qwen, {
      hardware: {...desktop, memoryTotalBytes: 64 * GiB,
        gpu: {...desktop.gpu, memoryTotalBytes: 24 * GiB}},
      backends: ["vulkan", "cpu"], protection: DEFAULT_SETTINGS, vulkanDeviceCount: 1,
    });
    expect(result.placement).toBe("gpu");
    expect(result.admissionBytes).toBe(qwen.sizeBytes + 2 * GiB);
    expect(result.estimatedBytes).toBe(qwen.sizeBytes + 2 * GiB);
  });

  it("compares current headroom separately and never adds shared GPU memory to RAM", () => {
    const options = {
      hardware: {...desktop, os: "Darwin", memoryTopology: "unified" as const, memoryUsedBytes: 24 * GiB},
      backends: ["cpu", "metal"] as const, protection: DEFAULT_SETTINGS,
    };
    const result = estimateImageMemory(modular, options);
    expect(result.placement).toBe("shared");
    expect(result.currentHeadroomInsufficient).toBe(true);
    expect(result.vramCapacityBytes).toBeNull();
    expect(result.tone).toBe("warning");
  });
});
