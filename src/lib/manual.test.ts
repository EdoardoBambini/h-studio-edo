import { describe, expect, it } from "vitest";
import { manualHeadingId, manualLink } from "./manual";

describe("bundled manual navigation", () => {
  it("keeps table of contents inside the app and resolves repository documentation", () => {
    expect(manualLink("#models-and-profiles")).toBe("#manual-models-and-profiles");
    expect(manualHeadingId("Models and profiles")).toBe("models-and-profiles");
    expect(manualLink("PROFILES.md#sampling")).toBe("https://github.com/hammon5tl/h-studio/blob/main/docs/PROFILES.md#sampling");
    expect(manualLink("https://tailscale.com/download")).toBe("https://tailscale.com/download");
  });
  it("rejects local, executable, credentialed and arbitrary relative links", () => {
    for (const url of ["file:///etc/passwd", "javascript:alert(1)", "../secret", "https://user:secret@example.com", "http://example.com"]) {
      expect(manualLink(url)).toBeUndefined();
    }
  });
});
