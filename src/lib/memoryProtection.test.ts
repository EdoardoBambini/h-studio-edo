import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./bridge";
import { MEMORY_PROTECTION_MODES, memoryPoolPolicy, memoryPoolPolicyKey } from "./memoryProtection";
import type { MemoryProtectionMode } from "./types";

const GiB = 1024 ** 3;
const resolve = (mode: MemoryProtectionMode, pool: "ram" | "vram", size = 64) => memoryPoolPolicy({...DEFAULT_SETTINGS, memoryProtectionMode: mode}, pool, size * GiB)!;
describe("memory protection policy previews", () => {
  it("resolves the three layered RAM presets and their fixed reserves", () => {
    expect(resolve("strict", "ram")).toEqual({reserveBytes:4 * GiB, limitBytes:Math.floor(51.2 * GiB)});
    expect(resolve("balanced", "ram")).toEqual({reserveBytes:2 * GiB, limitBytes:Math.floor(52.8 * GiB)});
    expect(resolve("relaxed", "ram")).toEqual({reserveBytes:0, limitBytes:Math.floor(56.8 * GiB)});
    for (const size of [1, 4, 8, 16, 64, 256]) {
      const limits = ["strict", "balanced", "relaxed"].map(mode => resolve(mode as MemoryProtectionMode, "ram", size).limitBytes);
      expect(limits[0]).toBeLessThanOrEqual(limits[1]);
      expect(limits[1]).toBeLessThanOrEqual(limits[2]);
      expect(resolve("strict", "ram", size).reserveBytes).toBeLessThanOrEqual(size * GiB / 4);
    }
  });
  it("resolves dedicated GPU presets with genuine zero reserve in Relaxed", () => {
    expect(resolve("relaxed", "vram", 24)).toEqual({reserveBytes:0, limitBytes:24 * GiB});
    expect(resolve("balanced", "vram", 24)).toEqual({reserveBytes:GiB, limitBytes:23 * GiB});
    expect(resolve("strict", "vram", 24)).toEqual({reserveBytes:2 * GiB, limitBytes:22 * GiB});
  });
  it("keeps Custom Auto semantics and manual ceilings independent of selected presets", () => {
    const custom = {...DEFAULT_SETTINGS, memoryProtectionMode:"custom" as const};
    expect(memoryPoolPolicy(custom, "ram", 64 * GiB)?.reserveBytes).toBe(Math.floor(64 * GiB / 10));
    expect(memoryPoolPolicy(custom, "ram", 16 * GiB)).toEqual(memoryPoolPolicy(DEFAULT_SETTINGS, "ram", 16 * GiB));
    expect(memoryPoolPolicy({...custom, memoryReserveMib:8192, runnerMemoryLimitMib:65536}, "ram", 64 * GiB)).toEqual({reserveBytes:8 * GiB, limitBytes:56 * GiB});
    expect(memoryPoolPolicy({...custom, vramReserveMib:4096, runnerVramLimitMib:24576}, "vram", 24 * GiB)).toEqual({reserveBytes:4 * GiB, limitBytes:20 * GiB});
    expect(memoryPoolPolicyKey(DEFAULT_SETTINGS, "vram", 24 * GiB)).toBe(memoryPoolPolicyKey({...DEFAULT_SETTINGS, vramReserveMib:4096, runnerVramLimitMib:4096}, "vram", 24 * GiB));
  });
  it("does not invent capacities or budgets when disabled", () => {
    for (const mode of MEMORY_PROTECTION_MODES) expect(memoryPoolPolicy({...DEFAULT_SETTINGS, memoryProtectionMode:mode}, "ram", null)).toBeUndefined();
    expect(memoryPoolPolicy({...DEFAULT_SETTINGS, memoryProtectionMode:"off"}, "ram", 64 * GiB)).toBeUndefined();
    expect(memoryPoolPolicyKey({...DEFAULT_SETTINGS, memoryProtectionMode:"off"}, "ram", 64 * GiB)).toBe("off");
    expect(memoryPoolPolicyKey({...DEFAULT_SETTINGS, memoryProtectionMode:"off", memoryReserveMib:8192}, "ram")).toBe("off");
  });
});
