import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({native: false, create: vi.fn(), system: vi.fn()}));
const icons = vi.hoisted(() => ({images: new Map(), close: vi.fn().mockResolvedValue(undefined)}));
vi.mock("./bridge", () => ({isNative: () => state.native}));
vi.mock("./nativeMenuIcons", () => ({nativeMenuIcons: vi.fn().mockResolvedValue(icons), popupSystemContextMenu: state.system}));
vi.mock("@tauri-apps/api/menu", () => ({Menu: {new: state.create}, Submenu: {new: vi.fn(async options => ({...options,kind:"Submenu",rid:99,close:vi.fn().mockResolvedValue(undefined)}))}}));
vi.mock("@tauri-apps/api/dpi", () => ({LogicalPosition: class { constructor(public x: number, public y: number) {} }}));

describe("native action menus", () => {
  beforeEach(() => {vi.resetModules(); vi.stubGlobal("navigator", {platform: "Win32"}); state.native = false; state.create.mockReset(); state.system.mockReset(); icons.images.clear(); icons.close.mockClear();});
  afterEach(() => vi.unstubAllGlobals());

  it("leaves browser clients on the floating menu path", async () => {
    // Plain HTTP LAN clients do not expose secure-context randomUUID().
    vi.stubGlobal("crypto", {getRandomValues: vi.fn()});
    const {showNativeActionMenu} = await import("./actionMenu");
    expect(await showNativeActionMenu([{id:"edit",label:"Edit"}], {x:20,y:30})).toBe(false);
    expect(state.create).not.toHaveBeenCalled();
  });

  it("keeps submenus and disabled actions identical to their floating equivalents", async () => {
    state.native = true;
    const popup = vi.fn().mockResolvedValue(undefined), close = vi.fn().mockResolvedValue(undefined), action = vi.fn();
    state.create.mockResolvedValue({popup,close});
    const {showNativeActionMenu} = await import("./actionMenu");
    const disabled = {id:"locked",label:"Delete",disabled:true,action};
    const items = [{id:"project",label:"Project",items:[{id:"one",label:"Design & code",action},disabled]}];
    expect(await showNativeActionMenu(items,{x:40,y:60})).toBe(true);
    const generated = state.create.mock.calls[0][0].items[0];
    expect(generated.items[0].text).toBe("Design && code");
    expect(generated.items[1].enabled).toBe(false);
    generated.items[1].action(); expect(action).not.toHaveBeenCalled();
    generated.items[0].action(); expect(action).toHaveBeenCalledTimes(1);
    expect(items[0].items[0].label).toBe("Design & code");
    expect(popup).toHaveBeenCalledWith(expect.objectContaining({x:40,y:60}));
    expect(icons.close).toHaveBeenCalledOnce();
    // GTK popups can still be open when popup() returns.
    expect(close).not.toHaveBeenCalled();
    await showNativeActionMenu([], {x:0,y:0});
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("uses macOS system vectors and routes only enabled leaf selections", async () => {
    state.native = true; vi.stubGlobal("navigator", {platform: "MacIntel"});
    const rename = vi.fn(), child = vi.fn();
    const {showNativeActionMenu} = await import("./actionMenu");
    const entries = [{id:"rename",label:"Design & code",icon:"edit" as const,action:rename},
      {id:"project",label:"Project",disabled:true,items:[{id:"child",label:"Child",action:child}]},
      {id:"delete",label:"Delete",danger:true}];
    state.system.mockImplementationOnce(async items => items[0].id);
    await showNativeActionMenu(entries,{x:15,y:20});
    expect(rename).toHaveBeenCalledOnce();
    expect(state.create).not.toHaveBeenCalled();
    const items = state.system.mock.calls[0][0];
    expect(items[0].label).toBe("Design & code");
    expect(items[0].icon).toBe("edit");
    expect(items[1].items[0].disabled).toBe(true);
    expect(items[2].separatorBefore).toBe(true);
    state.system.mockImplementationOnce(async items => items[1].items[0].id);
    await showNativeActionMenu(entries,{x:15,y:20}); expect(child).not.toHaveBeenCalled();
    state.system.mockResolvedValueOnce(null);
    await showNativeActionMenu(entries,{x:15,y:20}); expect(rename).toHaveBeenCalledOnce();
    state.system.mockImplementationOnce(async items => items[1].id);
    await showNativeActionMenu(entries,{x:15,y:20}); expect(child).not.toHaveBeenCalled();
  });

  it("ignores a superseded macOS popup result and handles dismissal", async () => {
    state.native = true; vi.stubGlobal("navigator", {platform: "MacIntel"});
    let finish!: (id: string | null) => void;
    const selected = vi.fn();
    state.system.mockImplementationOnce(() => new Promise(resolve => {finish=resolve;})).mockResolvedValueOnce(null);
    const {showNativeActionMenu} = await import("./actionMenu");
    const first = showNativeActionMenu([{id:"old",label:"Old",action:selected}],{x:1,y:1});
    await vi.waitFor(() => expect(state.system).toHaveBeenCalledOnce());
    await showNativeActionMenu([{id:"new",label:"New"}],{x:2,y:2});
    finish(state.system.mock.calls[0][0][0].id); await first;
    expect(selected).not.toHaveBeenCalled();
    expect(state.create).not.toHaveBeenCalled();
  });

  it("groups destructive actions and preserves icons at every native menu level", async () => {
    state.native = true;
    const image = {rid:42}; icons.images.set("folder", image);
    state.create.mockResolvedValue({popup:vi.fn().mockResolvedValue(undefined),close:vi.fn()});
    const {showNativeActionMenu} = await import("./actionMenu");
    await showNativeActionMenu([
      {id:"rename",label:"Rename"},
      {id:"project",label:"Project",icon:"folder",items:[
        {id:"one",label:"Project one",icon:"folder"},
        {id:"remove",label:"Remove from project",separatorBefore:true},
      ]},
      {id:"delete",label:"Delete",danger:true},
      {id:"delete-extra",label:"Delete extra",danger:true},
    ],{x:0,y:0});
    const entries = state.create.mock.calls[0][0].items;
    expect(entries.map((item: {id?:string;item?:string}) => item.id?.split(":").at(-1) || item.item)).toEqual(["rename","project","Separator","delete","delete-extra"]);
    expect(entries[1].icon).toBe(image);
    expect(entries[1].items[0].icon).toBe(image);
    expect(entries[1].items[1]).toEqual({item:"Separator"});
    expect(icons.close).toHaveBeenCalledOnce();
  });

  it("releases temporary icon handles when native construction fails", async () => {
    state.native = true; state.create.mockRejectedValue(new Error("Cannot construct menu"));
    const {showNativeActionMenu} = await import("./actionMenu");
    await expect(showNativeActionMenu([{id:"one",label:"One"}],{x:0,y:0})).rejects.toThrow("Cannot construct menu");
    expect(icons.close).toHaveBeenCalledOnce();
  });

  it("releases failed popups and reports errors without silently changing menu type", async () => {
    state.native = true;
    const error = new Error("Native menu unavailable"), close = vi.fn().mockResolvedValue(undefined);
    state.create.mockResolvedValue({popup:vi.fn().mockRejectedValue(error),close});
    const {showNativeActionMenu} = await import("./actionMenu");
    await expect(showNativeActionMenu([], {x:0,y:0})).rejects.toThrow(error);
    expect(close).toHaveBeenCalledOnce();
  });

  it("keeps newer native action handlers intact when an older construction finishes late", async () => {
    state.native = true;
    let resolveFirst!: (menu: unknown) => void;
    const oldMenu = {popup: vi.fn().mockResolvedValue(undefined), close: vi.fn().mockResolvedValue(undefined)};
    const newMenu = {popup: vi.fn().mockResolvedValue(undefined), close: vi.fn().mockResolvedValue(undefined)};
    state.create.mockImplementationOnce(() => new Promise(resolve => {resolveFirst = resolve;})).mockResolvedValueOnce(newMenu);
    const {showNativeActionMenu} = await import("./actionMenu");
    const first = showNativeActionMenu([{id: "rename", label: "Rename"}], {x: 0, y: 0});
    await vi.waitFor(() => expect(state.create).toHaveBeenCalledTimes(1));
    await showNativeActionMenu([{id: "rename", label: "Rename"}], {x: 1, y: 1});
    const firstId = state.create.mock.calls[0][0].items[0].id;
    const secondId = state.create.mock.calls[1][0].items[0].id;
    expect(firstId).not.toBe(secondId);
    resolveFirst(oldMenu);
    await first;
    expect(oldMenu.close).toHaveBeenCalledOnce();
    expect(oldMenu.popup).not.toHaveBeenCalled();
    expect(newMenu.close).not.toHaveBeenCalled();
    expect(newMenu.popup).toHaveBeenCalledOnce();
  });

  it("reports async action failures through the common notification event", async () => {
    const target = new EventTarget(), notify = vi.fn();
    target.addEventListener("hstudio-action-error",notify);
    vi.stubGlobal("window",target);
    const {runMenuAction} = await import("./actionMenu");
    await expect(runMenuAction({id:"fail",label:"Edit",action:async () => {throw new Error("Could not save");}})).resolves.toBeUndefined();
    await vi.waitFor(() => expect(notify).toHaveBeenCalledOnce());
    expect((notify.mock.calls[0][0] as CustomEvent).detail).toBe("Could not save");
  });
});
