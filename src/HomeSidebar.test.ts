import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { HomeSidebar, HomeWorkspace } from "./HomeSidebar";

describe("Home workspace", () => {
  it("exposes Overview and API access with the correct selected child", () => {
    const html = renderToStaticMarkup(createElement(HomeSidebar, {page:"connections", onNavigate:()=>{}}));
    expect(html).toContain('id="home-sidebar"');
    expect(html).toMatch(/aria-current="page"[\s\S]*?API access/);
    expect(html).toContain("Overview");
    expect(html).not.toContain("is-collapsed");
  });
  it("keeps a collapsed workspace inert and makes static previews independent", () => {
    const collapsed = renderToStaticMarkup(createElement(HomeSidebar, {page:"overview", sidebarOpen:false, onNavigate:()=>{}}));
    expect(collapsed).toContain("is-collapsed");
    expect(collapsed).toContain('aria-hidden="true"');
    const preview = renderToStaticMarkup(createElement(HomeSidebar, {page:"overview", sidebarOpen:false, preview:true, onNavigate:()=>{}}));
    expect(preview).not.toContain("is-collapsed");
    expect(preview).not.toContain('id="home-sidebar"');
  });
  it("owns its scroll area and a single bottom version footer", () => {
    const html = renderToStaticMarkup(createElement(HomeWorkspace, {page:"overview", sidebarOpen:true,
      onNavigate:()=>{}, appVersion:"test", children:createElement("p",null,"Content")}));
    expect(html).toContain('data-workspace-scroll="home-overview"');
    expect(html.match(/aria-label="App version"/g)).toHaveLength(1);
  });
});
