import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { UserManual } from "./UserManual";

describe("offline user manual", () => {
  it("bundles the full guide with a working table of contents", () => {
    const html = renderToStaticMarkup(createElement(UserManual));
    const anchors = [...html.matchAll(/href="#([^"]+)"/g)].map(match => match[1]);
    const headings = [...html.matchAll(/id="([^"]+)"/g)].map(match => match[1]);
    expect(anchors.length).toBeGreaterThan(8);
    for (const id of anchors) expect(headings).toContain(id);
    expect(new Set(headings).size).toBe(headings.length);
    expect(html).toContain("hStudio user manual");
    expect(html).toContain("Provider before login");
    expect(html).not.toContain("<iframe");
    expect(html).not.toContain("<img");
  });
});
