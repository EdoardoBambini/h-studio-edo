import { describe, expect, it } from "vitest";
import { manualActionForLabel, manualChapterForSection, manualDocument, manualHeadingId, manualLink, manualSections, searchManualChapters } from "./manual";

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
  it("keeps complete topic text and maps subsections to their parent without parsing fenced examples", () => {
    const guide = manualDocument("# Guide\nIntro.\n\n## Contents\n- [Models](#models)\n\n## Models\nFiles.\n```md\n## Fake heading\n```\n### Import files\nAdd a folder.\n\n## Chat\nSend a message.\n");
    expect(guide.introduction).toBe("# Guide\nIntro.");
    expect(guide.chapters.map(item => item.title)).toEqual(["Models", "Chat"]);
    expect(guide.chapters[0].markdown).toContain("## Fake heading");
    expect(manualChapterForSection(guide.chapters, "manual-import-files")?.title).toBe("Models");
    expect(manualChapterForSection(guide.chapters, "manual-fake-heading")).toBeUndefined();
    expect(manualChapterForSection(guide.chapters, "unknown")).toBeUndefined();
  });
  it("finds topics by their instructions as well as title and preserves their order", () => {
    const {chapters} = manualDocument("## Models\nAdd a folder.\n## Chat\nUse an external endpoint.\n## Connections\nSet the external endpoint URL.");
    expect(searchManualChapters(chapters, "external endpoint").map(item => item.title)).toEqual(["Chat", "Connections"]);
    expect(searchManualChapters(chapters, " FOLDER ").map(item => item.title)).toEqual(["Models"]);
    expect(searchManualChapters(chapters, "no match")).toEqual([]);
    expect(searchManualChapters(chapters, "")).toEqual(chapters);
  });
  it("allowlists navigation and dialog destinations without making setup commands executable", () => {
    expect(manualActionForLabel("Model settings")).toBe("models");
    expect(manualActionForLabel("API access")).toBe("connections");
    expect(manualActionForLabel("Home → Overview")).toBe("home");
    expect(manualActionForLabel("Home → API access")).toBe("connections");
    expect(manualActionForLabel("Provider control panel")).toBe("provider");
    expect(manualActionForLabel("Chat sharing")).toBe("sharing");
    expect(manualActionForLabel("Settings → Desktop startup")).toBe("startup");
    expect(manualActionForLabel("Settings → Memory protection")).toBe("memory");
    expect(manualActionForLabel("Settings → Tools")).toBe("chatTools");
    for (const label of ["Start provider", "Delete model", "Full access", "Install Tailscale", "Save changes", "Run setup"]) {
      expect(manualActionForLabel(label)).toBeUndefined();
    }
  });
});
