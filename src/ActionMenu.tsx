import { Fragment, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { ControlHint } from "./ui";
import { menuSeparatorBefore, runMenuAction, type ActionMenuItem } from "./lib/actionMenu";
import "./action-menu.css";

interface MenuPanelProps {
  items: ActionMenuItem[];
  x: number;
  y: number;
  onClose: () => void;
  label: string;
  submenu?: boolean;
  anchor?: HTMLButtonElement;
  returnToParent?: () => void;
  focusOnOpen?: boolean;
  initialFocus?: "first" | "last";
  rootAnchor?: HTMLElement | null;
}

function MenuPanel({items, x, y, onClose, label, submenu, anchor, returnToParent, focusOnOpen = true, initialFocus = "first", rootAnchor}: MenuPanelProps) {
  const node = useRef<HTMLDivElement>(null);
  const [opened, setOpened] = useState<string | null>(null);
  const [keyboardSubmenu, setKeyboardSubmenu] = useState(false);
  const anchors = useRef(new Map<string, HTMLButtonElement>());
  const [position, setPosition] = useState({left: x, top: y, visible: false});
  useLayoutEffect(() => {
    const menu = node.current;
    if (!menu) return;
    const measure = () => {
      const bounds = menu.getBoundingClientRect(), parent = anchor?.getBoundingClientRect(), root = rootAnchor?.getBoundingClientRect();
      let left = parent ? parent.right + 3 : root?.left ?? x;
      if (parent && left + bounds.width > innerWidth - 8) left = parent.left - bounds.width - 3;
      let top = parent?.top ?? (root ? root.bottom + 6 : y);
      if (root && top + bounds.height > innerHeight - 8) top = root.top - bounds.height - 6;
      setPosition({left: Math.max(8, Math.min(left, innerWidth - bounds.width - 8)),
        top: Math.max(8, Math.min(top, innerHeight - bounds.height - 8)), visible: true});
    };
    measure();
    const observer = new ResizeObserver(measure); observer.observe(menu);
    window.addEventListener("resize", measure);
    return () => { observer.disconnect(); window.removeEventListener("resize", measure); };
  }, [x, y, anchor, rootAnchor, focusOnOpen]);
  useLayoutEffect(() => {
    if (!position.visible || !focusOnOpen || !node.current) return;
    const buttons = node.current.querySelectorAll<HTMLButtonElement>(":scope > .control-hint button:not(:disabled), :scope > button:not(:disabled), :scope > .tooltip-trigger button:not(:disabled)");
    (buttons[initialFocus === "last" ? buttons.length - 1 : 0] || node.current).focus({preventScroll: true});
  }, [position.visible, focusOnOpen, initialFocus]);
  const active = items.find(item => item.id === opened && item.items?.length && !item.disabled);
  return createPortal(<>
    <div ref={node} role="menu" tabIndex={-1} aria-label={label} className="action-menu surface-popover"
      style={{left: position.left, top: position.top, visibility: position.visible ? "visible" : "hidden"}}
      data-action-menu="" onContextMenu={event => event.preventDefault()} onKeyDown={event => {
        event.stopPropagation();
        if (event.key === "Escape" || event.key === "Tab") { if (event.key === "Escape") event.preventDefault(); onClose(); return; }
        if (event.key === "ArrowLeft" && submenu) {event.preventDefault(); returnToParent?.(); return;}
        const buttons = [...(node.current?.querySelectorAll<HTMLButtonElement>(":scope > button:not(:disabled)") || [])];
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
          event.preventDefault();
          const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
            : index < 0 ? (event.key === "ArrowDown" ? 0 : buttons.length - 1)
            : (index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
          buttons[next]?.focus({preventScroll: true});
        } else if (event.key === "ArrowRight") {
          const item = items.find(item => anchors.current.get(item.id) === document.activeElement);
          if (item?.items?.length) {event.preventDefault(); setKeyboardSubmenu(true); setOpened(item.id);}
        }
      }}>
      {items.map((item, index) => <Fragment key={item.id}>{menuSeparatorBefore(items, index) && <div role="separator" className="action-menu-separator"/>}<ControlHint reason={item.disabled ? item.reason || "" : ""}><button ref={element => {if (element) anchors.current.set(item.id, element); else anchors.current.delete(item.id);}}
        type="button" role="menuitem" className={item.danger ? "danger" : undefined} disabled={item.disabled}
        aria-haspopup={item.items?.length ? "menu" : undefined} aria-expanded={item.items?.length ? opened === item.id : undefined}
        onPointerEnter={event => {if (event.pointerType === "touch") return; setKeyboardSubmenu(false); setOpened(!item.disabled && item.items?.length ? item.id : null);}}
        onClick={() => {
          if (item.items?.length) {setKeyboardSubmenu(true); setOpened(item.id);}
          else {onClose(); runMenuAction(item);}
        }}>
        {item.icon && <Icon name={item.icon}/>}<span>{item.label}</span>{item.items?.length ? <Icon name="chevron"/> : null}
      </button></ControlHint></Fragment>)}
    </div>
    {active?.items && <MenuPanel key={active.id} items={active.items} x={x} y={y} anchor={anchors.current.get(active.id)}
      submenu label={active.label} onClose={onClose} focusOnOpen={keyboardSubmenu}
      returnToParent={() => {setOpened(null); anchors.current.get(active.id)?.focus({preventScroll: true});}}/>}
  </>, document.body);
}

export function ActionMenu({items, x, y, onClose, label = "Actions", initialFocus, trigger}: {
  items: ActionMenuItem[]; x: number; y: number; onClose: () => void; label?: string; initialFocus?: "first" | "last"; trigger?: HTMLElement | null;
}) {
  const callback = useRef(onClose); callback.current = onClose;
  // Child layout effects focus the first menu item before this effect runs.
  const returnFocus = useRef(document.activeElement);
  useLayoutEffect(() => {
    const previous = returnFocus.current;
    const outside = (event: PointerEvent) => {
      if (trigger?.contains(event.target as Node)) return;
      if (!(event.target instanceof Element) || !event.target.closest("[data-action-menu]")) callback.current();
    };
    const dismiss = () => callback.current();
    const scroll = (event: Event) => {
      if (trigger && (!(event.target instanceof Element) || !event.target.closest("[data-action-menu]"))) dismiss();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("scroll", scroll, true);
    window.addEventListener("blur", dismiss);
    return () => {
      document.removeEventListener("pointerdown", outside, true); window.removeEventListener("blur", dismiss);
      document.removeEventListener("scroll", scroll, true);
      if (previous instanceof HTMLElement && previous.isConnected && document.activeElement?.closest("[data-action-menu]")) previous.focus({preventScroll: true});
    };
  }, [trigger]);
  return <MenuPanel items={items} x={x} y={y} label={label} onClose={onClose} initialFocus={initialFocus} rootAnchor={trigger}/>;
}
