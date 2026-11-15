import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu, Submenu, type MenuOptions } from "@tauri-apps/api/menu";
import type { IconName } from "../icons";
import { isNative } from "./bridge";
import { nativeMenuIcons, popupSystemContextMenu, type SystemContextItem } from "./nativeMenuIcons";

export interface ActionMenuItem {
  id: string;
  label: string;
  icon?: IconName;
  disabled?: boolean;
  danger?: boolean;
  separatorBefore?: boolean;
  reason?: string;
  action?: () => void | Promise<void>;
  items?: ActionMenuItem[];
}

/** Keep action groups identical in OS menus and their in-app equivalents. */
export function menuSeparatorBefore(items: Pick<ActionMenuItem, "danger" | "separatorBefore">[], index: number) {
  return index > 0 && (!!items[index].separatorBefore || !!items[index].danger !== !!items[index - 1].danger);
}

export async function runMenuAction(item: ActionMenuItem) {
  if (item.disabled || !item.action) return;
  try {
    await item.action();
  } catch (error) { reportMenuError(error); }
}

function reportMenuError(error: unknown) {
  window.dispatchEvent(new CustomEvent("hstudio-action-error", {
    detail: error instanceof Error ? error.message : String(error),
  }));
}

// GTK may return before its popup closes. Keep at most one native menu alive,
// replacing it on the next request instead of destroying an open popup.
let currentMenu: Menu | undefined;
let generation = 0;
// Tauri routes native actions by a process-wide item ID. A superseded popup
// must not replace (or remove on close) the handlers of a newer popup.
// This is an identity namespace, not a security token. Avoid secure-context-only
// APIs because the same module is also imported by the LAN web chat.
const nativeMenuScope = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;

export async function showNativeActionMenu(items: ActionMenuItem[], position: {x: number; y: number}): Promise<boolean> {
  if (!isNative()) return false;
  const epoch = ++generation;
  const previous = currentMenu;
  currentMenu = undefined;
  if (previous) await previous.close();
  if (typeof navigator !== "undefined" && navigator.platform.startsWith("Mac")) {
    const actions = new Map<string, ActionMenuItem>();
    const convertSystem = (entries: ActionMenuItem[], path: number[] = [], inheritedDisabled = false): SystemContextItem[] => entries.map((item, index) => {
      const currentPath = [...path, index];
      const id = `hstudio-context:${nativeMenuScope}:${epoch}:${currentPath.join(".")}:${item.id}`;
      const disabled = inheritedDisabled || !!item.disabled;
      actions.set(id, {...item, disabled});
      return {id, label: item.label, icon: item.icon, disabled, separatorBefore: menuSeparatorBefore(entries, index),
        ...(item.items ? {items: convertSystem(item.items, currentPath, disabled)} : {})};
    });
    const selected = await popupSystemContextMenu(convertSystem(items), position);
    if (epoch === generation && selected) {
      const item = actions.get(selected);
      if (item && !item.items) await runMenuAction(item);
    }
    return true;
  }
  const icons = await nativeMenuIcons(items);
  const submenus: Submenu[] = [];
  const convert = async (entries: ActionMenuItem[], path: number[] = []): Promise<NonNullable<MenuOptions["items"]>> => {
    const result: NonNullable<MenuOptions["items"]> = [];
    for (const [index, item] of entries.entries()) {
      if (menuSeparatorBefore(entries, index)) result.push({item: "Separator"});
      const options = {
      id: `hstudio-context:${nativeMenuScope}:${epoch}:${[...path, index].join(".")}:${item.id}`,
      text: item.label.replace(/&/g, "&&"),
      enabled: !item.disabled,
      ...(item.icon && icons.images.has(item.icon) ? {icon: icons.images.get(item.icon)} : {}),
      };
      if (item.items) {
        // Construct explicitly: an inline item with both `icon` and `items`
        // matches Tauri's icon-item payload before its submenu payload.
        const submenu = await Submenu.new({...options, items: await convert(item.items, [...path, index])});
        submenus.push(submenu); result.push(submenu);
      } else result.push({...options, action: () => runMenuAction(item)});
    }
    return result;
  };
  // Tauri copies the image into each native item during construction.
  // The temporary image handles need not outlive that construction.
  let menu: Menu;
  try { menu = await Menu.new({items: await convert(items)}); }
  finally { await Promise.allSettled([icons.close(), ...submenus.map(submenu => submenu.close())]); }
  if (epoch !== generation) { await menu.close(); return true; }
  currentMenu = menu;
  try { await menu.popup(new LogicalPosition(position.x, position.y)); }
  catch (error) {
    if (currentMenu === menu) currentMenu = undefined;
    await menu.close();
    throw error;
  }
  return true;
}
