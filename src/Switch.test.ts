import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Switch } from "./ui";

const render = (checked: boolean, indeterminate?: boolean) => renderToStaticMarkup(
  createElement(Switch, {checked, indeterminate, label: "All tools", onChange() {}}));

describe("aggregate switch accessibility", () => {
  it("uses checkbox semantics throughout an aggregate control's three states", () => {
    const mixed = render(false, true);
    expect(mixed).toContain('role="checkbox"');
    expect(mixed).toContain('aria-checked="mixed"');
    expect(mixed).toContain('class="switch mixed"');
    for (const checked of [false, true]) {
      const html = render(checked, false);
      expect(html).toContain('role="checkbox"');
      expect(html).toContain(`aria-checked="${checked}"`);
      expect(html).not.toContain('aria-checked="mixed"');
    }
  });
  it("keeps ordinary switches boolean and never assigns them mixed semantics", () => {
    expect(render(true)).toContain('role="switch" aria-checked="true"');
    expect(render(false)).toContain('role="switch" aria-checked="false"');
  });
});
