import { describe, expect, it } from "vitest";
import { gpuMemoryAttributionDescription, memoryPercent, resourceSegments } from "./resourceUsage";

describe("resource attribution", () => {
  it("subtracts hStudio from the measured total instead of stacking it on top", () => {
    expect(resourceSegments(75, 25)).toEqual({ used: 75, app: 25, system: 50 });
    expect(resourceSegments(memoryPercent(48, 64), memoryPercent(16, 64)))
      .toEqual({ used: 75, app: 25, system: 50 });
  });
  it("distinguishes measured zero from attribution that the driver cannot provide", () => {
    expect(resourceSegments(75, 0)).toEqual({ used: 75, app: 0, system: 75 });
    expect(resourceSegments(75, null)).toEqual({ used: 75, app: null, system: 75 });
    expect(resourceSegments(undefined, 25)).toEqual({ used: null, app: null, system: null });
  });
  it("falls back to a single total if independently sampled counters disagree", () => {
    expect(resourceSegments(20, 25)).toEqual({ used: 20, app: null, system: 20 });
    expect(resourceSegments(50, -1)).toEqual({ used: 50, app: null, system: 50 });
  });
  it("never draws past the track or emits non-finite CSS", () => {
    expect(resourceSegments(120, 80)).toEqual({ used: 100, app: 80, system: 20 });
    expect(resourceSegments(-5, 5)).toEqual({ used: 0, app: null, system: 0 });
    expect(resourceSegments(Infinity, NaN)).toEqual({ used: null, app: null, system: null });
    expect(memoryPercent(1, 0)).toBeNull();
    expect(memoryPercent(undefined, 100)).toBeNull();
    expect(memoryPercent(0, 100)).toBe(0);
  });
  it("explains conservative GPU accounting without pretending shared buffers are private", () => {
    expect(gpuMemoryAttributionDescription("private-resident-lower-bound")).toContain("conservative lower bound");
    expect(gpuMemoryAttributionDescription("private-resident-lower-bound")).toContain("Shared GPU buffers remain in System");
    expect(gpuMemoryAttributionDescription(null)).toBeUndefined();
  });
});
