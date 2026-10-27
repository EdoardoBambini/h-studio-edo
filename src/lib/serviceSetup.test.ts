import { describe, expect, it } from "vitest";
import { serviceSetupPhase } from "./serviceSetup";
import type { SystemServiceStatus } from "./types";

const installed: SystemServiceStatus = {
  supported: true,
  setupRequired: true,
  installed: true,
  controlReady: true,
  enabled: false,
  active: false,
  mode: "service",
  reason: null,
};

describe("runner service onboarding", () => {
  it("blocks native controls until the first status check completes", () => {
    expect(serviceSetupPhase(true, null, true, null)).toBe("checking");
    expect(serviceSetupPhase(true, null, false, null)).toBe("error");
  });

  it("requires both an installed service and permission to control it", () => {
    for (const status of [
      { ...installed, installed: false },
      { ...installed, controlReady: false },
      { ...installed, installed: false, controlReady: false },
    ]) {
      expect(serviceSetupPhase(true, status, false, null)).toBe("install");
    }
    expect(serviceSetupPhase(true, installed, false, null)).toBe("ready");
  });

  it("does not require startup at boot or an already running service", () => {
    expect(serviceSetupPhase(true, installed, false, null)).toBe("ready");
  });

  it("keeps failed checks blocking even after an earlier successful check", () => {
    expect(serviceSetupPhase(true, installed, false, "Service status failed")).toBe("error");
    expect(serviceSetupPhase(true, null, true, "Service status failed")).toBe("error");
  });

  it("does not install a Linux service in browser previews or on other platforms", () => {
    expect(serviceSetupPhase(false, null, false, null)).toBe("ready");
    expect(serviceSetupPhase(true, { ...installed, setupRequired: false, installed: false, controlReady: false }, false, null)).toBe("ready");
  });
});
