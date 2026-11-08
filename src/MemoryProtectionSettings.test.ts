import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./lib/bridge";
import type { AppSnapshot } from "./lib/types";
import { MemoryProtectionSettings } from "./MemoryProtectionSettings";

const system: AppSnapshot["system"] = {hostname:"host", os:"Linux", cpuName:"CPU", cpuPercent:0, memoryUsedBytes:12e9, memoryTotalBytes:64e9, memoryTopology:"dedicated", gpu:{name:"GPU", memoryKind:"dedicated", memoryUsedBytes:18e9, memoryTotalBytes:24e9, usagePercent:0, temperatureC:null, powerWatts:null}};
const render = (host = system) => renderToStaticMarkup(createElement(MemoryProtectionSettings, {settings:DEFAULT_SETTINGS, system:host, onChange:()=>{}}));
describe("memory protection settings", () => {
  it("shows separate video and host memory controls", () => {
    const html = render();
    expect(html).toContain("VRAM reserve");
    expect(html).toContain("GPU memory limit");
    expect(html).toContain("System RAM reserve");
    expect(html).toContain("Provider RAM limit");
    expect(html).toContain("including the desktop and other applications");
    expect(html).toContain("hStudio releases models first");
  });
  it("explains the layered automatic process budget separately from the system reserve", () => {
    const html = render();
    expect(html).toContain("75% of the first 16 GiB of RAM and 85% of the rest");
    expect(html).toContain("capped at total RAM minus the reserve");
    expect(html).toContain("Auto leaves 10% with a 2 GiB minimum");
  });
  it("uses a single physical pool for detected unified memory", () => {
    const html = render({...system, memoryTopology:"unified", gpu:{...system.gpu!, memoryKind:"unified", memoryUsedBytes:null, memoryTotalBytes:null}});
    expect(html).toContain("Unified memory reserve");
    expect(html).not.toContain("VRAM reserve");
    expect(html).not.toContain("GPU memory protection");
  });
  it("keeps RAM controls available when GPU topology cannot be established", () => {
    const html = render({...system, memoryTopology:"unknown", gpu:null});
    expect(html).toContain("RAM protection remains active");
    expect(html).toContain("System RAM reserve");
    expect(html).not.toContain("VRAM reserve");
  });
  it("places the enabled switch in the panel header and disables both pools together", () => {
    const html = renderToStaticMarkup(createElement(MemoryProtectionSettings, {settings:{...DEFAULT_SETTINGS, memoryProtectionEnabled:false}, system, onChange:()=>{}}));
    const header = html.slice(html.indexOf('class="panel-header"'), html.indexOf('class="panel-body"'));
    expect(header).toContain('role="switch"');expect(header).toContain('aria-checked="false"');
    expect(html).toContain("Memory protection disabled");expect(html).toContain('class="locked-content" inert="" aria-hidden="true"');
    expect(html).toContain("Memory-based recovery and protective stops are disabled");
    expect(html).toContain("Model loading and idle unloading still apply");
    expect(html).not.toContain("RAM protection remains active");
  });

});
