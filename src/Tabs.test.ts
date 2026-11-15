import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Tabs } from "./Tabs";

describe("shared tab rail", () => {
  it("preserves caller tab and panel associations", () => {
    const html = renderToStaticMarkup(createElement(Tabs, {
      as: "nav", role: "tablist", "aria-label": "Model settings", className: "catalog-settings-tabs",
      children: [
        createElement("button", {key: "folders", role: "tab", id: "folders-tab", "aria-controls": "folders", "aria-selected": true}, "Folders"),
        createElement("button", {key: "marketplaces", role: "tab", id: "marketplaces-tab", "aria-controls": "marketplaces", "aria-selected": false}, "Marketplaces"),
      ],
    }));
    expect(html).toContain('<nav role="tablist" aria-label="Model settings" class="tabs catalog-settings-tabs">');
    expect(html).toContain('class="tabs-highlight" aria-hidden="true"');
    expect(html).toContain('id="folders-tab" aria-controls="folders" aria-selected="true"');
    expect(html).toContain('id="marketplaces-tab" aria-controls="marketplaces" aria-selected="false"');
  });
  it("retains pressed-button group semantics in modal sections", () => {
    const html = renderToStaticMarkup(createElement(Tabs, {
      role: "group", "aria-label": "Profile sections",
      children: createElement("button", {type: "button", "aria-pressed": true}, "GPU"),
    }));
    expect(html).toContain('role="group" aria-label="Profile sections"');
    expect(html).toContain('aria-pressed="true"');
    expect(html).not.toContain('role="tab"');
  });
});
