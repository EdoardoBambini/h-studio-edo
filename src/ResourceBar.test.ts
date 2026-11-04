import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ResourceBar } from "./ResourceBar";

const render = (value?: number | null, appValue?: number | null) => renderToStaticMarkup(createElement(ResourceBar, {label:"RAM", value, appValue}));

describe("resource bars", () => {
  it("names the resource and reports the whole used amount to assistive technology", () => {
    const html = render(75, 25);
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-label="RAM"');
    expect(html).toContain('aria-valuenow="75"');
    expect(html).toContain('aria-valuetext="75% used; System 50%; hStudio 25%"');
    expect(html).toContain('style="width:50%"');
    expect(html).toContain('style="width:25%"');
    expect(html).toContain('>System</span>');
    expect(html).toContain('>hStudio</span>');
  });
  it("does not label unmeasured GPU attribution as zero hStudio usage", () => {
    const html = render(60);
    expect(html).toContain('>Total</span>');
    expect(html).not.toContain('>hStudio</span>');
    expect(html).not.toContain('resource-usage-app');
  });
  it("reports unavailable counters without a fake percentage or empty legend", () => {
    const html = render(null);
    expect(html).toContain('aria-valuetext="Usage unavailable"');
    expect(html).not.toContain('aria-valuenow');
    expect(html).not.toContain('resource-usage-legend');
    expect(render(0, 0)).toContain('aria-valuenow="0"');
  });
});
