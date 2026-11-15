import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Disclosure, DisclosureStateContext, type DisclosureState, type DisclosureStateCache } from "./Disclosure";
import { Switch } from "./ui";

function markup(state?: DisclosureState, open?: boolean, stateKey = "turn:reasoning") {
  const cache: DisclosureStateCache = new Map(state ? [[stateKey, state]] : []);
  const tree = createElement(DisclosureStateContext.Provider, {value: cache},
    createElement(Disclosure, {summary: "Reasoning", stateKey, open, lazy: true, children: "Long reasoning details"}));
  return {html: renderToStaticMarkup(tree), cache};
}

describe("remembered chat disclosures", () => {
  it("restores a manual expansion when the controlled default has not changed", () => {
    const saved = {expanded: true, opened: true, inputOpen: false};
    const {html, cache} = markup(saved, false);
    expect(html).toContain('data-expanded="true"');
    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain('aria-hidden="false"');
    expect(html).toContain("Long reasoning details");
    expect(cache.get("turn:reasoning")).toBe(saved); // Rendering only reads caller-owned state.
  });

  it("retains mounted-once details after a closed disclosure leaves the viewport", () => {
    const {html} = markup({expanded: false, opened: true, inputOpen: false}, false);
    expect(html).toContain('data-expanded="false"');
    expect(html).toContain('aria-hidden="true" inert=""');
    expect(html).toContain("Long reasoning details");
    expect(markup({expanded: false, opened: false, inputOpen: false}, false).html)
      .not.toContain("Long reasoning details");
  });

  it("respects a working-to-complete state change while offscreen", () => {
    const {html} = markup({expanded: true, opened: true, inputOpen: true}, false);
    expect(html).toContain('data-expanded="false"');
    expect(html).toContain("Long reasoning details");
    const resumed = markup({expanded: false, opened: true, inputOpen: false}, true).html;
    expect(resumed).toContain('data-expanded="true"');
  });

  it("keeps remembered local state when no controlled value is supplied", () => {
    expect(markup({expanded: true, opened: true, inputOpen: false}).html)
      .toContain('data-expanded="true"');
  });

  it("does not persist or change ordinary non-chat disclosures", () => {
    const closed = renderToStaticMarkup(createElement(Disclosure,
      {summary: "Details", stateKey: "unscoped", lazy: true, children: "Deferred details"}));
    expect(closed).toContain('data-expanded="false"');
    expect(closed).not.toContain("Deferred details");
    const open = renderToStaticMarkup(createElement(Disclosure,
      {summary: "Details", defaultOpen: true, lazy: true, children: "Deferred details"}));
    expect(open).toContain('data-expanded="true"');
    expect(open).toContain("Deferred details");
  });

  it("renders header actions outside the disclosure trigger", () => {
    const html = renderToStaticMarkup(createElement(Disclosure, {
      summary: "All tools", children: "Tool controls",
      headerActions: createElement(Switch, {checked: false, indeterminate: true, label: "All tools", onChange() {}}),
    }));
    expect(html).toContain('class="disclosure-heading"');
    const trigger = html.match(/<button[^>]*class="disclosure-trigger"[^>]*>[\s\S]*?<\/button>/)?.[0];
    const actions = html.match(/<div class="disclosure-header-actions">([\s\S]*?)<\/div>/);
    expect(trigger).toBeDefined();
    expect(actions).not.toBeNull();
    // The action may have a tooltip wrapper, but must remain a sibling of the
    // closed trigger rather than an interactive control nested inside it.
    expect(trigger).not.toContain('role="checkbox"');
    expect(actions!.index).toBeGreaterThan(html.indexOf(trigger!) + trigger!.length - 1);
    expect(actions![1]).toMatch(/<button[^>]*role="checkbox"[^>]*aria-checked="mixed"/);
    expect(html.match(/<button/g)).toHaveLength(2);
    expect(html).toContain('data-expanded="false"');
  });
});
