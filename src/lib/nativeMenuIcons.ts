import { Image } from "@tauri-apps/api/image";
import { invoke } from "@tauri-apps/api/core";
import { NativeIcon } from "@tauri-apps/api/menu";
import type { IconName } from "../icons";
import { materialGlyphs, materialIconNames } from "../materialSymbols";
import type { ActionMenuItem } from "./actionMenu";

export interface SystemContextItem {
  id: string; label: string; icon?: IconName; disabled?: boolean;
  separatorBefore?: boolean; items?: SystemContextItem[];
}

/** Keep AppKit's own vector/template NSImages intact at every display scale. */
export function popupSystemContextMenu(items: SystemContextItem[], position: {x: number; y: number}) {
  return invoke<string | null>("show_system_context_menu", {...position, items, viewportWidth: window.innerWidth, viewportHeight: window.innerHeight});
}

// Windows uses the bitmap bridge. macOS and Linux keep system theme images.
const pixels = new Map<string, Uint8Array>();
const SIZE = 18;

/** GTK resolves these native symbols through its icon theme at display scale. */
export function linuxMenuSymbol(name: IconName): NativeIcon | undefined {
  const symbols: Partial<Record<IconName, NativeIcon>> = {
    close: NativeIcon.StopProgressFreestanding, trash: NativeIcon.TrashEmpty,
    folder: NativeIcon.Folder, folderOpen: NativeIcon.RevealFreestanding,
    plus: NativeIcon.Add, check: NativeIcon.MenuOnState, disabled: NativeIcon.Remove,
    settings: NativeIcon.PreferencesGeneral,
    copy: NativeIcon.MultipleDocuments, file: NativeIcon.MultipleDocuments,
    attachment: NativeIcon.FollowLinkFreestanding, info: NativeIcon.Info, help: NativeIcon.Info,
    external: NativeIcon.FollowLinkFreestanding, arrowLeft: NativeIcon.GoLeft, arrowRight: NativeIcon.GoRight,
    plug: NativeIcon.Network, layers: NativeIcon.ColumnView,
    model: NativeIcon.Computer, apiProfile: NativeIcon.PreferencesGeneral,
    search: NativeIcon.QuickLook, refresh: NativeIcon.Refresh,
  };
  return symbols[name];
}

function iconPixels(name: IconName, color: string) {
  const key = `${name}:${color}`;
  let rgba = pixels.get(key);
  if (rgba) return rgba;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = SIZE;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("Cannot draw menu icons.");
  const glyph = materialGlyphs[materialIconNames[name]];
  const [x, y, width, height] = glyph.viewBox.split(/\s+/).map(Number);
  context.scale(SIZE / width, SIZE / height);
  context.translate(-x, -y);
  context.fillStyle = color;
  for (const path of glyph.paths) context.fill(new Path2D(path.d));
  rgba = new Uint8Array(context.getImageData(0, 0, SIZE, SIZE).data);
  pixels.set(key, rgba);
  return rgba;
}

export async function nativeMenuIcons(items: ActionMenuItem[]) {
  const names = new Set<IconName>();
  const collect = (entries: ActionMenuItem[]) => entries.forEach(item => {
    if (item.icon) names.add(item.icon);
    if (item.items) collect(item.items);
  });
  collect(items);
  const images = new Map<IconName, Image | NativeIcon>();
  const close = async () => { await Promise.allSettled([...images.values()].filter((image): image is Image => typeof image !== "string").map(image => image.close())); };
  try {
    if (typeof navigator !== "undefined" && /linux/i.test(navigator.platform)) {
      for (const name of names) {
        const symbol = linuxMenuSymbol(name);
        if (symbol) images.set(name, symbol);
      }
      return {images, close};
    }
    // Native menus follow the window's appearance, which the app also applies
    // to its CSS theme. Use two fixed monochrome variants to bound the cache.
    const color = document.documentElement.dataset.theme === "light" ? "#383838" : "#d4d4d4";
    for (const name of names) images.set(name, await Image.new(iconPixels(name, color), SIZE, SIZE));
    return {images, close};
  } catch (error) { await close(); throw error; }
}
