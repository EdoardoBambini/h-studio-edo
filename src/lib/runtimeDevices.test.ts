import { describe, expect, it } from "vitest";
import {
  effectiveRuntimeDevices, runtimeAutoLabel, runtimeInheritedLabel,
  runtimeSelectionAvailable, runtimeTweakAvailability,
  resolveRuntimeSelection, runtimeSelectionIdentities,
  type RuntimeBackend, type RuntimeDevice, type RuntimeDeviceReport,
} from "./runtimeDevices";

const devices: RuntimeDevice[] = [
  {id: "CUDA0", name: "NVIDIA first", backend: "cuda", vendor: "nvidia", memoryKind: "dedicated"},
  {id: "CUDA1", name: "NVIDIA second", backend: "cuda", vendor: "nvidia", memoryKind: "dedicated"},
  {id: "Vulkan0", name: "Radeon discrete", backend: "vulkan", vendor: "amd", memoryKind: "dedicated"},
  {id: "Vulkan1", name: "Radeon integrated", backend: "vulkan", vendor: "amd", memoryKind: "unified"},
  {id: "Vulkan2", name: "NVIDIA via Vulkan", backend: "vulkan", vendor: "nvidia", memoryKind: "dedicated"},
  {id: "ROCm0", name: "Radeon via HIP", backend: "hip", vendor: "amd", memoryKind: "dedicated"},
];
const report = (backend: RuntimeBackend = "cuda", ids = ["CUDA0", "CUDA1"]): RuntimeDeviceReport => ({
  devices, warning: null, recommended: {backend, deviceIds: ids},
  capabilities: {vulkanMemoryWorkaround: true, cudaLargerLaunchQueues: true},
});
const configuration = (device = "") => ({device, modelProfiles: [] as {enabled: boolean; device: string | null; draft: {device: string | null} | null}[]});

describe("runtime device presentation and applicable controls", () => {
  it("persists physical devices across ordinal changes without substituting another GPU", () => {
    const current = {...report(), devices: [
      {...devices[0],id:"CUDA1",identity:"cuda:pci:0000:03:00.0",hardwareId:"pci:0000:03:00.0"},
      {...devices[1],id:"CUDA0",identity:"cuda:pci:0000:04:00.0",hardwareId:"pci:0000:04:00.0"},
    ]};
    expect(resolveRuntimeSelection(current,"CUDA0",["cuda:pci:0000:03:00.0"])).toBe("CUDA1");
    expect(resolveRuntimeSelection(current,"CUDA0",["cuda:pci:0000:05:00.0"])).toBeNull();
    expect(runtimeSelectionIdentities(current,"CUDA1")).toEqual(["cuda:pci:0000:03:00.0"]);
    expect(runtimeSelectionIdentities(current,"CUDA1,missing")).toEqual([]);
    expect(resolveRuntimeSelection(current,"",["old"])).toBe("");
    expect(resolveRuntimeSelection(current,"none",["old"])).toBe("none");
    expect(runtimeSelectionAvailable({...current,devices:[{...current.devices[0],verification:"failed"}]},"CUDA1")).toBe(false);
    expect(runtimeSelectionAvailable({...current,devices:[{...current.devices[0],verification:"inconclusive"}]},"CUDA1")).toBe(true);
  });
  it("labels only the native runtime recommendation, including CPU fallback", () => {
    expect(runtimeAutoLabel(null)).toBe("Auto");
    expect(runtimeAutoLabel({devices, warning: null})).toBe("Auto");
    expect(runtimeAutoLabel(report())).toBe("Auto — CUDA");
    expect(runtimeAutoLabel(report("vulkan", ["Vulkan0"]))).toBe("Auto — Vulkan");
    expect(runtimeAutoLabel(report("cpu", []))).toBe("Auto — CPU");
  });

  it("resolves exact Auto and inherited targets without guessing unknown IDs", () => {
    expect(effectiveRuntimeDevices(report(), "").map(device => device.id)).toEqual(["CUDA0", "CUDA1"]);
    expect(effectiveRuntimeDevices(report(), "", "Vulkan0").map(device => device.id)).toEqual(["Vulkan0"]);
    expect(effectiveRuntimeDevices(report(), "none", "Vulkan0")).toEqual([]);
    expect(effectiveRuntimeDevices(report(), "missing")).toEqual([]);
    expect(effectiveRuntimeDevices(report(), "Vulkan0,missing")).toEqual([]);
    expect(runtimeInheritedLabel(report(), "")).toBe("Auto — CUDA");
    expect(runtimeInheritedLabel(report(), "Vulkan0")).toBe("Radeon discrete · Vulkan0");
  });

  it("keeps valid multi-device configurations distinct from unavailable choices", () => {
    expect(runtimeSelectionAvailable(report(), "CUDA0, CUDA1")).toBe(true);
    expect(runtimeSelectionAvailable(report(), "CUDA0, missing")).toBe(false);
    expect(effectiveRuntimeDevices(report(), "CUDA0,CUDA0")).toHaveLength(1);
    expect(runtimeSelectionAvailable(null, "none")).toBe(true);
  });

  it("shows Vulkan memory controls for applicable devices regardless of vendor", () => {
    expect(runtimeTweakAvailability(report(), configuration("Vulkan0")).vulkanMemoryWorkaround).toBe(true);
    expect(runtimeTweakAvailability(report(), configuration("Vulkan2")).vulkanMemoryWorkaround).toBe(true);
    for (const device of ["CUDA0", "Vulkan1", "ROCm0", "none", "missing"]) {
      expect(runtimeTweakAvailability(report(), configuration(device)).vulkanMemoryWorkaround).toBe(false);
    }
    expect(runtimeTweakAvailability(report("vulkan", ["Vulkan0"]), configuration()).vulkanMemoryWorkaround).toBe(true);
    expect(runtimeTweakAvailability(report(), configuration()).vulkanMemoryWorkaround).toBe(false);
    const unknown = {...report(), devices: devices.map(device => device.id === "Vulkan0" ? {...device, memoryKind: "unknown" as const} : device)};
    expect(runtimeTweakAvailability(unknown, configuration("Vulkan0")).vulkanMemoryWorkaround).toBe(true);
  });

  it("includes enabled profile and auxiliary overrides but ignores disabled ones", () => {
    const config = configuration("CUDA0");
    config.modelProfiles = [{enabled: false, device: "Vulkan0", draft: null}];
    expect(runtimeTweakAvailability(report(), config).vulkanMemoryWorkaround).toBe(false);
    config.modelProfiles[0].enabled = true;
    expect(runtimeTweakAvailability(report(), config).vulkanMemoryWorkaround).toBe(true);
    config.modelProfiles = [{enabled: true, device: null, draft: {device: "Vulkan0"}}];
    expect(runtimeTweakAvailability(report(), config).vulkanMemoryWorkaround).toBe(true);
    config.modelProfiles = [{enabled: true, device: "ROCm0", draft: {device: null}}];
    expect(runtimeTweakAvailability(report(), config).vulkanMemoryWorkaround).toBe(false);
  });

  it("shows larger CUDA queues only for a group of multiple distinct CUDA GPUs", () => {
    expect(runtimeTweakAvailability(report(), configuration()).cudaLargerLaunchQueues).toBe(true);
    for (const value of ["CUDA0", "CUDA0,CUDA0", "Vulkan0,Vulkan2", "ROCm0", "none"]) {
      expect(runtimeTweakAvailability(report(), configuration(value)).cudaLargerLaunchQueues).toBe(false);
    }
    const config = configuration("Vulkan0");
    config.modelProfiles = [{enabled: true, device: "CUDA0,CUDA1", draft: null}];
    expect(runtimeTweakAvailability(report(), config).cudaLargerLaunchQueues).toBe(true);
    config.modelProfiles[0].enabled = false;
    expect(runtimeTweakAvailability(report(), config).cudaLargerLaunchQueues).toBe(false);
  });

  it("honors explicit missing runtime capabilities and unknown reports", () => {
    const unsupported = {...report(), capabilities: {vulkanMemoryWorkaround: false, cudaLargerLaunchQueues: false}};
    expect(runtimeTweakAvailability(unsupported, configuration("Vulkan0"))).toEqual({vulkanMemoryWorkaround: false, cudaLargerLaunchQueues: false});
    expect(runtimeTweakAvailability(unsupported, configuration())).toEqual({vulkanMemoryWorkaround: false, cudaLargerLaunchQueues: false});
    expect(runtimeTweakAvailability(null, configuration())).toEqual({vulkanMemoryWorkaround: false, cudaLargerLaunchQueues: false});
  });
});
