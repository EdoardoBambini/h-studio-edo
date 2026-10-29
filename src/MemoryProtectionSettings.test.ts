import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./lib/bridge";
import type { AppSnapshot } from "./lib/types";
import { MemoryProtectionSettings } from "./MemoryProtectionSettings";

const system: AppSnapshot["system"] = {hostname:"host", os:"Linux", cpuName:"CPU", cpuPercent:0, memoryUsedBytes:12e9, memoryTotalBytes:64e9, memoryTopology:"dedicated", gpu:{name:"GPU", memoryKind:"dedicated", memoryUsedBytes:18e9, memoryTotalBytes:24e9, usagePercent:0, temperatureC:null, powerWatts:null}};
const render = (host = system) => renderToStaticMarkup(createElement(MemoryProtectionSettings, {settings:DEFAULT_SETTINGS, system:host, onChange:()=>{}}));
describe("memory protection settings", () => {
  it("shows separate video and host memory settings with honest GPU-wide semantics", () => {
    const html = render();
    expect(html).toContain("VRAM reserve");
    expect(html).toContain("Includes other apps");
    expect(html).toContain("System RAM reserve");
    expect(html).toContain("Counts each runner process once");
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
});
