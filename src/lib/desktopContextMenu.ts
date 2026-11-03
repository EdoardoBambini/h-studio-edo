import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu } from "@tauri-apps/api/menu";
import { isNative } from "./bridge";

type TextMenu = "edit" | "read" | "copy" | "password";
const menus = new Map<TextMenu, Promise<Menu>>();

function textMenu(kind: TextMenu) {
  let menu = menus.get(kind);
  if (!menu) {
    menu = Menu.new({
      items: kind === "edit"
        ? [{ item: "Cut" }, { item: "Copy" }, { item: "Paste" }, { item: "SelectAll" }]
        : kind === "read" ? [{ item: "Copy" }, { item: "SelectAll" }]
        : kind === "password" ? [{ item: "Paste" }, { item: "SelectAll" }] : [{ item: "Copy" }],
    }).catch(error => { menus.delete(kind); throw error; });
    menus.set(kind, menu);
  }
  return menu;
}

/** Run after component handlers: suppress only the WebView's fallback menu. */
export function initializeDesktopContextMenu() {
  if (!isNative()) return;
  document.addEventListener("contextmenu", event => {
    if (event.defaultPrevented) return;
    event.preventDefault();
    const target = event.target instanceof Element ? event.target.closest("input, textarea, [contenteditable]") : null;
    let kind: TextMenu | undefined;
    if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) {
      if (target.disabled) return;
      // Non-text inputs have no editing menu; password text must not be copied.
      if (target instanceof HTMLInputElement && target.type === "password") {
        if (target.readOnly) return;
        kind = "password";
      } else {
        if (target instanceof HTMLInputElement && !["text", "search", "url", "email", "tel", "number"].includes(target.type)) return;
        kind = target.readOnly ? "read" : "edit";
      }
      target.focus({ preventScroll: true });
    } else if (target instanceof HTMLElement && target.isContentEditable) {
      kind = "edit";
    } else if (window.getSelection()?.toString()) {
      kind = "copy";
    }
    if (!kind) return;
    const position = new LogicalPosition(event.clientX, event.clientY);
    void textMenu(kind).then(menu => menu.popup(position)).catch(error => {
      console.error("Could not open text context menu", error);
    });
  });
}
