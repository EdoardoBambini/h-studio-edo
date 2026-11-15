import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { UserManual } from "./UserManual";
import manual from "../docs/USER_MANUAL.md?raw";
import { manualDocument } from "./lib/manual";

describe("offline user manual", () => {
  it("opens with task guides and a model-to-conversation diagram", () => {
    const html = renderToStaticMarkup(createElement(UserManual));
    expect(html).toContain("hStudio user manual");
    expect(html).toContain("Quick guides");
    expect(html).toContain("From model file to conversation");
    expect(html).toContain('aria-label="Search topics"');
    expect(html).not.toContain('type="search"');
    expect(html).not.toContain("The Auto RAM process budget");
    expect(html).not.toContain("<iframe");
    expect(html).not.toContain("<img");
  });
  it("retains every topic and its subsection targets without duplicate heading IDs", () => {
    const {chapters} = manualDocument(manual);
    expect(chapters.length).toBeGreaterThan(10);
    for (const chapter of chapters) {
      const html = renderToStaticMarkup(createElement(UserManual, {selectedSection: chapter.id}));
      const ids = [...html.matchAll(/id="([^"]+)"/g)].map(match => match[1]);
      expect(new Set(ids).size).toBe(ids.length);
      for (const section of chapter.sections) expect(ids).toContain(section.id);
      expect(html).toContain(chapter.title.replaceAll("&", "&amp;"));
    }
  });
  it("opens the parent topic for a subsection and exposes only safe app shortcuts", () => {
    const {chapters} = manualDocument(manual);
    const chapter = chapters.find(item => item.title === "API profiles and inference settings")!;
    const subsection = chapter.sections.find(item => item.level === 3)!;
    const html = renderToStaticMarkup(createElement(UserManual, {selectedSection:subsection.id, onOpenAction:()=>{}}));
    expect(html).toContain(`id="${chapter.id}"`);
    expect(html).toContain('aria-label="Open API access"');
    expect(html).toContain('aria-label="Open Provider control panel"');
    expect(html).not.toContain('aria-label="Open Start provider"');
    expect(html).not.toContain('aria-label="Open Delete model"');
  });
});
