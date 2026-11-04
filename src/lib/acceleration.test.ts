import {describe, expect, it} from "vitest";
import {accelerationBusy, accelerationProgress, accelerationStateLabel, shouldPromptAcceleration, type AccelerationStatus} from "./acceleration";

const candidate = {id: "cuda-12", backend: "cuda" as const, title: "CUDA acceleration", description: "Use CUDA on this GPU.", downloadBytes: 1000, deviceNames: ["NVIDIA GPU"]};
const status = (phase: AccelerationStatus["phase"] = "available"): AccelerationStatus => ({phase, candidate, downloadedBytes: 0, totalBytes: 1000, message: null, restartRequired: false});

describe("GPU acceleration offers", () => {
  it("opens startup suggestions only for actionable native candidates", () => {
    expect(shouldPromptAcceleration(status(), false)).toBe(true);
    expect(shouldPromptAcceleration(status(), true)).toBe(false);
    expect(shouldPromptAcceleration({...status(), candidate: null}, false)).toBe(false);
    expect(shouldPromptAcceleration(null, false)).toBe(false);
    for (const phase of ["unavailable", "downloading", "installing", "ready", "error"] as const) {
      expect(shouldPromptAcceleration(status(phase), false)).toBe(false);
    }
  });

  it("keeps installed components and errors separate from active work", () => {
    expect(accelerationBusy(status("downloading"))).toBe(true);
    expect(accelerationBusy(status("installing"))).toBe(true);
    for (const phase of ["unavailable", "available", "ready", "error"] as const) expect(accelerationBusy(status(phase))).toBe(false);
    expect(accelerationStateLabel(status("installing"))).toBe("Verifying and installing…");
    expect(accelerationStateLabel(status("ready"))).toBe("Ready");
  });

  it("calculates bounded byte progress and uses the pinned download total as fallback", () => {
    expect(accelerationProgress({...status("downloading"), downloadedBytes: 250})).toBe(25);
    expect(accelerationProgress({...status("downloading"), downloadedBytes: 500, totalBytes: 0})).toBe(50);
    expect(accelerationProgress({...status("downloading"), downloadedBytes: 1200})).toBe(100);
    expect(accelerationProgress({...status("downloading"), downloadedBytes: -30})).toBe(0);
    expect(accelerationProgress({...status("downloading"), totalBytes: 0, candidate: {...candidate, downloadBytes: 0}})).toBeUndefined();
    expect(accelerationProgress({...status("downloading"), downloadedBytes: Number.NaN})).toBeUndefined();
    expect(accelerationProgress(status("installing"))).toBeUndefined();
  });
});
