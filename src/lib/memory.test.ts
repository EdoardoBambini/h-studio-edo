import { describe, expect, it } from "vitest";
import type { AppSnapshot } from "./types";
import { memoryPresentation } from "./memory";

const host: AppSnapshot["system"] = {
  hostname: "host", os: "Linux", cpuName: "CPU", cpuPercent: 0,
  memoryUsedBytes: 12e9, memoryTotalBytes: 64e9, memoryTopology: "dedicated",
  gpu: {name: "GPU", memoryKind: "dedicated", memoryUsedBytes: 18e9, memoryTotalBytes: 24e9, usagePercent: 30, temperatureC: null, powerWatts: null},
};
describe("memory pools on Home", () => {
  it("keeps dedicated VRAM separate from system RAM", () => {
    expect(memoryPresentation(host)).toMatchObject({dedicated: true, unified: false, label: "GPU memory", used: 18e9, total: 24e9});
  });
  it.each(["macOS", "Windows", "Linux"])("shows one shared physical pool on a detected unified %s host", os => {
    expect(memoryPresentation({...host, os, memoryTopology: "unified", gpu: {...host.gpu!, memoryKind: "unified", memoryUsedBytes: null, memoryTotalBytes: null}}))
      .toMatchObject({dedicated: false, unified: true, label: "Unified memory", used: 12e9, total: 64e9});
  });
  it("does not infer unified memory from the OS or invent VRAM for CPU/unknown devices", () => {
    expect(memoryPresentation({...host, os: "macOS", memoryTopology: "unknown", gpu: null}))
      .toMatchObject({dedicated: false, unified: false, label: "System memory", used: 12e9, total: 64e9});
    expect(memoryPresentation(null)).toMatchObject({label: "System memory", used: undefined, total: undefined});
  });
});
