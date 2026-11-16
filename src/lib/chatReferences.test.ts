import { describe, expect, it } from "vitest";
import { chatReferenceHref, extensionChatReference, PAGE_CHAT_REFERENCES, parseChatReference } from "./chatReferences";

describe("chat reference destinations", () => {
  it("round trips installed object identities without interpreting them as paths", () => {
    for (const kind of ["skill", "plugin", "model", "chat", "project"] as const) {
      const id = "package:source:owner/name with space";
      const href = chatReferenceHref(kind, id);
      expect(parseChatReference(href)).toEqual({kind, id});
    }
    expect(parseChatReference("hstudio://skill/builtin%3Aimage-generation")).toEqual({kind: "skill", id: "builtin:image-generation"});
  });
  it("accepts only existing UI actions and denies executable or unscoped destinations", () => {
    expect(parseChatReference("hstudio://page/chatTools")).toEqual({kind: "page", id: "chatTools"});
    expect(parseChatReference("hstudio://page/memory")).toEqual({kind: "page", id: "memory"});
    for (const href of ["hstudio://page/delete", "hstudio://shell/rm", "hstudio://page/home?run=start", "hstudio://page/home#x", "hstudio://user:pass@page/home", "hstudio://skill/", "hstudio://skill/%00", "hstudio://skill/a/b", "hstudio://skill/%", "https://page/home", "javascript:alert(1)"]) {
      expect(parseChatReference(href), href).toBeUndefined();
    }
  });
  it("reuses the manual's allowed actions for ordinary navigation", () => {
    for (const target of PAGE_CHAT_REFERENCES) {
      expect(parseChatReference(target.href)?.kind).toBe("page");
      expect(target.icon).toBeTruthy();
      expect(target.autoLink).toBe(target.label.includes(" → "));
    }
  });
  it("recognizes a full extension breadcrumb with readable labels and stable identity", () => {
    const target = extensionChatReference({kind: "skill", id: "builtin:image-generation", name: "Image generation"});
    expect(target.aliases).toContain("Extensions > Skills > Image generation");
    expect(target.aliases).toContain("Extensions → Skills → Image generation");
    expect(target.label).toBe("Image generation");
    expect(parseChatReference(target.href)).toEqual({kind: "skill", id: "builtin:image-generation"});
  });
});
