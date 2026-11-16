import {afterEach, expect, it, vi} from "vitest";
import {NativeIcon} from "@tauri-apps/api/menu";
import {nativeMenuIcons} from "./nativeMenuIcons";

afterEach(() => vi.unstubAllGlobals());

it("keeps Linux menu and submenu icons as theme symbols without rasterizing them", async () => {
  vi.stubGlobal("navigator", {platform:"Linux x86_64"});
  const createElement = vi.fn(() => {throw new Error("Unexpected bitmap rendering");});
  vi.stubGlobal("document", {createElement});
  const result = await nativeMenuIcons([
    {id:"project",label:"Project",icon:"folder",items:[{id:"delete",label:"Delete",icon:"trash"}]},
    {id:"unsupported",label:"Rename",icon:"edit"},
  ]);
  expect(result.images.get("folder")).toBe(NativeIcon.Folder);
  expect(result.images.get("trash")).toBe(NativeIcon.TrashEmpty);
  expect(result.images.has("edit")).toBe(false);
  expect(createElement).not.toHaveBeenCalled();
  await expect(result.close()).resolves.toBeUndefined();
});
