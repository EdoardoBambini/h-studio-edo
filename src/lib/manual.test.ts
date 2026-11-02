import { describe, expect, it } from "vitest";
import { manualHeadingId, manualLink, manualSections } from "./manual";

describe("bundled manual navigation", () => {
  it("indexes real sections while ignoring the inline contents and fenced examples", () => {
    const sections = manualSections("# Manual\n## Contents\n## Models\n### **API** profiles\n```md\n## Example\n```\n## Chat\n");
    expect(sections).toEqual([
      {id: "manual-models", title: "Models", level: 2},
      {id: "manual-api-profiles", title: "API profiles", level: 3},
      {id: "manual-chat", title: "Chat", level: 2},
    ]);
  });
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
