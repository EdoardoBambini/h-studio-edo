import { describe, expect, it } from "vitest";
import { AUTO_CONTEXT } from "./modelContext";
import { DEFAULT_SETTINGS } from "./bridge";
import { memoryConfiguration, profileMemoryConfiguration } from "./memoryConfiguration";
import type { AppSnapshot, ModelProfile, ScannedModel } from "./types";
import type { RuntimeDeviceReport } from "./runtimeDevices";

const system = {
  os: "Linux", memoryTopology: "dedicated", memoryTotalBytes: 64 * 1024 ** 3, memoryUsedBytes: 8 * 1024 ** 3,
  gpu: {id: "/sys/devices/0000:01:00.0", name: "First GPU", memoryKind: "dedicated", memoryTotalBytes: 24 * 1024 ** 3, memoryUsedBytes: 4 * 1024 ** 3},
} as AppSnapshot["system"];
const report: RuntimeDeviceReport = {warning: null, devices: [
  {id: "Vulkan0", name: "First GPU", backend: "vulkan", vendor: "amd", memoryKind: "dedicated", totalMemoryMib: 24576, hardwareId: "pci:0000:01:00.0", identity: "vulkan:pci:0000:01:00.0"},
  {id: "Vulkan1", name: "Second GPU", backend: "vulkan", vendor: "amd", memoryKind: "dedicated", totalMemoryMib: 8192, hardwareId: "pci:0000:02:00.0", identity: "vulkan:pci:0000:02:00.0"},
], recommended: {backend: "vulkan", deviceIds: ["Vulkan0"]}};

describe("memory preview follows the real device configuration", () => {
  it("honors CPU only even with All GPU layers", () => {
    const result = memoryConfiguration({...DEFAULT_SETTINGS, device: "none", gpuLayers: "all"}, null, report, system);
    expect(result.options.backend).toBe("cpu");
    expect(result.hardware).toBe(system);
  });
  it("uses the selected secondary GPU capacity without borrowing primary GPU usage", () => {
    const result = memoryConfiguration({...DEFAULT_SETTINGS, device: "Vulkan1"}, null, report, system);
    expect(result.hardware?.gpu?.memoryTotalBytes).toBe(8 * 1024 ** 3);
    expect(result.hardware?.gpu?.memoryUsedBytes).toBeNull();
  });
  it("resolves physical identities before reading the device capacity", () => {
    const result = memoryConfiguration({...DEFAULT_SETTINGS, device: "Vulkan1", deviceIdentities: ["vulkan:pci:0000:01:00.0"]}, null, report, system);
    expect(result.hardware?.gpu).toBe(system.gpu);
  });
  it("keeps missing identity and multi-GPU allocations uncertain", () => {
    const missing = memoryConfiguration({...DEFAULT_SETTINGS, device: "Vulkan0", deviceIdentities: ["missing"]}, null, report, system);
    expect(missing.hardware?.gpu).toBeNull();
    expect(missing.deviceReason).toContain("unavailable");
    const multiple = memoryConfiguration({...DEFAULT_SETTINGS, device: "Vulkan0,Vulkan1"}, null, report, system);
    expect(multiple.hardware?.gpu).toBeNull();
    expect(multiple.hardware?.memoryTopology).toBe("unknown");
    expect(multiple.deviceReason).toContain("multi-GPU");
  });
  it("does not borrow unified topology from a different GPU", () => {
    const unknown = {...report, devices: report.devices.map(device => ({...device, memoryKind: "unknown" as const}))};
    const result = memoryConfiguration({...DEFAULT_SETTINGS, device: "Vulkan1"}, null, unknown, {...system, memoryTopology: "unified"});
    expect(result.hardware?.memoryTopology).toBe("unknown");
    expect(result.hardware?.gpu?.memoryKind).toBe("unknown");
  });
});

describe("profile preview matches generated presets", () => {
  const model = {path: "/primary.gguf", contextLength: 8192} as ScannedModel;
  const base: ModelProfile = {
    id: "preview", apiAlias: "preview", name: "Preview", modelPath: model.path, enabled: true,
    contextSize: null, device: null, deviceIdentities: [], flashAttention: null, fit: null, draft: null,
    gpuLayers: null, reasoning: "auto", reasoningBudget: null, reasoningEffort: null,
    temperature: null, topP: null, topK: null, minP: null, repeatPenalty: null,
  };
  const draft: NonNullable<ModelProfile["draft"]> = {modelPath: "/draft.gguf", specType: "draft-simple", device: null, gpuLayers: "all", draftMax: 8, sampling: "greedy"};
  const settings = {...DEFAULT_SETTINGS, contextSize: 32768, device: "Vulkan0"};
  const preview = (profile: ModelProfile, defaults = settings) => profileMemoryConfiguration(defaults, profile, report, system, model, [model]);
  it("clamps inherited context but preserves deliberate profile overrides", () => {
    expect(preview(base).contextTokens).toBe(8192);
    expect(preview({...base, contextSize: 32768}).contextTokens).toBe(32768);
    expect(preview({...base, contextSize: 0}).contextTokens).toBe(8192);
    expect(profileMemoryConfiguration({...settings, contextSize: 0}, base, report, system, {...model, contextLength: null}, [model]).contextTokens).toBe(0);
  });
  it("keeps automatic primary and draft context unresolved until the engine fits it", () => {
    const automatic = preview({...base, contextSize: AUTO_CONTEXT, draft}, settings);
    expect(automatic.contextTokens).toBe(AUTO_CONTEXT);
    expect(automatic.options.draft?.contextTokens).toBeUndefined();
  });
  it("uses DFlash's implicit attention default without overriding explicit choices", () => {
    const profile: ModelProfile = {...base, draft: {...draft, specType: "draft-dflash"}};
    expect(preview(profile).options.flashAttention).toBe("on");
    expect(preview({...profile, flashAttention: "off"}).options.flashAttention).toBe("off");
    expect(preview(profile).options.draft?.contextTokens).toBe(8192);
  });
  it("does not merge draft and primary GPUs with matching old ordinals but different identities", () => {
    const profile = {...base, device: "Vulkan0", deviceIdentities: [report.devices[0].identity!], draft: {
      ...draft, device: "Vulkan0", deviceIdentities: [report.devices[1].identity!],
    }};
    expect(preview(profile).options.draft?.backend).toBe("unknown");
    expect(preview(profile).options.draft?.gpuLayers).toBe("auto");
    profile.draft.device = "Vulkan1";
    profile.draft.deviceIdentities = [report.devices[0].identity!];
    expect(preview(profile).options.draft?.backend).toBe("vulkan");
    expect(preview(profile).options.draft?.gpuLayers).toBe("all");
  });
  it("inherits primary physical selection and keeps a separate CPU draft in RAM", () => {
    const profile = {...base, draft: {...draft}};
    expect(preview(profile).options.draft?.backend).toBe("vulkan");
    expect(preview(profile).options.draft?.backend).toBe(preview(profile).options.backend);
    profile.draft.device = "none";
    expect(preview(profile).options.draft?.backend).toBe("cpu");
    expect(preview(profile).options.draft?.gpuLayers).toBe("0");
  });
});
