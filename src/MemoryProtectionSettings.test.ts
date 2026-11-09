import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./lib/bridge";
import type { AppSnapshot, Settings } from "./lib/types";
import { MemoryProtectionSettings } from "./MemoryProtectionSettings";

const system: AppSnapshot["system"] = {hostname:"host", os:"Linux", cpuName:"CPU", cpuPercent:0, memoryUsedBytes:12e9, memoryTotalBytes:64 * 1024 ** 3, memoryTopology:"dedicated", gpu:{name:"GPU", memoryKind:"dedicated", memoryUsedBytes:18e9, memoryTotalBytes:24 * 1024 ** 3, usagePercent:0, temperatureC:null, powerWatts:null}};
const render = (settings: Settings = DEFAULT_SETTINGS, host = system) => renderToStaticMarkup(createElement(MemoryProtectionSettings, {settings, system:host, onChange:()=>{}}));
describe("memory protection settings", () => {
  it("uses one mode selector with Balanced by default and no enabled switch", () => {
    const html = render();
    const header = html.slice(html.indexOf('class="panel-header"'), html.indexOf('class="panel-body"'));
    expect(header).toContain('aria-label="Memory protection mode"');
    expect(header).toContain("Balanced");
    expect(header).not.toContain('role="switch"');
    expect(html.match(/role="combobox"/g)).toHaveLength(1);
    expect(html).toContain("52.8 GiB");
    expect(html).toContain("2 GiB reserved for the system");
    expect(html).toContain("23 GiB");
    expect(html).toContain("1 GiB VRAM reserved");
    expect(html).toContain("Budgets apply when models load.");
    expect(html).toContain("After a confirmed allocation failure during inference");
    expect(html).toContain("lets other requests finish before unloading their models");
  });
  it("shows manual controls only for Custom, including separate VRAM and RAM", () => {
    const html = render({...DEFAULT_SETTINGS, memoryProtectionMode:"custom"});
    expect(html.match(/role="combobox"/g)).toHaveLength(5);
    expect(html).toContain("VRAM reserve");
    expect(html).toContain("Total VRAM load limit");
    expect(html).toContain("System RAM reserve");
    expect(html).toContain("Provider RAM load limit");
    expect(html).toContain("including the desktop and other applications");
    expect(html).toContain("75% of the first 16 GiB of RAM and 85% of the rest");
    expect(html).toContain("Auto leaves 10%, with a 2 GiB minimum");
  });
  it("uses a single physical pool for unified memory", () => {
    const host = {...system, memoryTopology:"unified" as const, gpu:{...system.gpu!, memoryKind:"unified" as const, memoryUsedBytes:null, memoryTotalBytes:null}};
    const preset = render(DEFAULT_SETTINGS, host);
    expect(preset).toContain("Provider memory load budget");
    expect(preset).not.toContain("Total VRAM load budget");
    expect(preset).toContain("CPU and GPU share one memory pool");
    const custom = render({...DEFAULT_SETTINGS, memoryProtectionMode:"custom"}, host);
    expect(custom).toContain("Unified memory reserve");
    expect(custom).not.toContain("VRAM reserve");
  });
  it("keeps RAM protection and reports unknown GPU topology without inventing VRAM", () => {
    const html = render(DEFAULT_SETTINGS, {...system, memoryTopology:"unknown", gpu:null});
    expect(html).toContain("RAM load budgets still apply");
    expect(html).toContain("Provider RAM load budget");
    expect(html).not.toContain("VRAM reserved");
  });
  it("Off has no switch, manual controls, or disabled content to re-enable separately", () => {
    const html = render({...DEFAULT_SETTINGS, memoryProtectionMode:"off"});
    expect(html.match(/role="combobox"/g)).toHaveLength(1);
    expect(html).toContain("load budgets and allocation-error recovery");
    expect(html).toContain("The runtime still applies system and GPU driver limits.");
    expect(html).not.toContain('role="switch"');
    expect(html).not.toContain("Enable</button>");
    expect(html).not.toContain("locked-content");
    expect(html).not.toContain("Provider RAM load budget");
    expect(html).not.toContain("After a confirmed allocation failure during inference");
  });
  it("Relaxed reports zero reserved memory rather than reusing Auto sentinels", () => {
    const html = render({...DEFAULT_SETTINGS, memoryProtectionMode:"relaxed"});
    expect(html).toContain("0 MiB reserved for the system");
    expect(html).toContain("0 MiB VRAM reserved");
    expect(html).toContain("56.8 GiB");
    expect(html).toContain("24 GiB");
  });
  it("presets ignore preserved Custom values in their read-only budgets", () => {
    const html = render({...DEFAULT_SETTINGS, memoryReserveMib:16384, runnerMemoryLimitMib:4096, vramReserveMib:8192, runnerVramLimitMib:4096});
    expect(html).toContain("52.8 GiB");
    expect(html).toContain("23 GiB");
    expect(html).not.toContain("16 GiB reserved");
  });
});
