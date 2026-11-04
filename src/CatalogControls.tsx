import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./icons";
import { Button, ControlHint } from "./ui";
import "./catalog-controls.css";

export function CatalogHeader({title, subtitle, query, onQueryChange, searchLabel, onSettings, settingsLabel = "Catalog settings", children}: {
  title: string; subtitle: string; query: string; onQueryChange: (value: string) => void;
  searchLabel: string; onSettings: () => void; settingsLabel?: string; children?: ReactNode;
}) {
  return <header className="workspace-heading catalog-header">
    <div className="catalog-heading-copy"><h1>{title}</h1><p>{subtitle}</p></div>
    <div className="catalog-header-actions">
      <div className="search-field catalog-search"><Icon name="search"/><input type="search" value={query}
        aria-label={searchLabel} placeholder={searchLabel} maxLength={200} autoCorrect="off" autoCapitalize="none"
        spellCheck={false} autoComplete="off" onChange={event => onQueryChange(event.target.value)}/></div>
      <Button icon="settings" ariaLabel={settingsLabel} title={settingsLabel} onClick={onSettings}/>
      {children}
    </div>
  </header>;
}

export interface CatalogMenuItem {
  id: string; label: string; icon?: IconName; disabled?: boolean; reason?: string;
  danger?: boolean; keepOpen?: boolean; pending?: boolean; onSelect: () => void | Promise<void>;
}
function CatalogMenu({label, items, add = false}: {label: string; items: CatalogMenuItem[]; add?: boolean}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null), menu = useRef<HTMLDivElement>(null);
  const initialFocus = useRef<"first" | "last">("first");
  const [position, setPosition] = useState({left: 0, top: 0});
  useLayoutEffect(() => {
    if (!open) return;
    const node = menu.current, anchor = trigger.current;
    if (!node || !anchor) return;
    const update = () => {
      const bounds = anchor.getBoundingClientRect(), box = node.getBoundingClientRect();
      const below = bounds.bottom + 6;
      setPosition({left: Math.max(8, Math.min(bounds.right - box.width, innerWidth - box.width - 8)),
        top: Math.max(8, below + box.height <= innerHeight - 8 ? below : Math.min(bounds.top - box.height - 6, innerHeight - box.height - 8))});
    };
    update();
    const choices = [...node.querySelectorAll<HTMLElement>('button:not(:disabled),.control-hint[tabindex="0"]')];
    (choices[initialFocus.current === "last" ? choices.length - 1 : 0] || node).focus();
    const outside = (event: PointerEvent) => {
      if (!node.contains(event.target as Node) && !anchor.contains(event.target as Node)) setOpen(false);
    };
    const observer = new ResizeObserver(update);
    observer.observe(node); observer.observe(anchor);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("scroll", update, true);
    window.addEventListener("resize", update);
    return () => {
      observer.disconnect(); document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("scroll", update, true); window.removeEventListener("resize", update);
      if (node.contains(document.activeElement)) anchor.focus({preventScroll: true});
    };
  }, [open]);
  return <span className={add ? "catalog-add-control" : "catalog-item-menu"} onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>
    <button ref={trigger} type="button" className={add ? "button catalog-add-trigger" : "button small icon-only"} aria-label={label} aria-haspopup="menu" aria-expanded={open}
      onClick={() => {initialFocus.current = "first";setOpen(value => !value);}} onKeyDown={event => { if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault();initialFocus.current = event.key === "ArrowUp" ? "last" : "first";setOpen(true); } }}>{add ? <><Icon name="plus"/><span>Add</span><span className="catalog-add-chevron" data-open={open}><Icon name="chevronDown"/></span></> : <Icon name="dots"/>}</button>
    {open && createPortal(<div ref={menu} className="catalog-action-menu" role="menu" tabIndex={-1} aria-label={label} style={position}
      onClick={event => event.stopPropagation()} onKeyDown={event => {
        event.stopPropagation();
        if (event.key === "Escape") { event.preventDefault(); trigger.current?.focus({preventScroll: true}); setOpen(false); }
        if (event.key === "Tab") { trigger.current?.focus({preventScroll: true}); setOpen(false); }
        if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
          event.preventDefault();
          const choices = [...(menu.current?.querySelectorAll<HTMLElement>('button:not(:disabled),.control-hint[tabindex="0"]') || [])];
          if (!choices.length) return;
          const index = choices.indexOf(document.activeElement as HTMLElement);
          const next = event.key === "Home" ? 0 : event.key === "End" ? choices.length - 1 : (index + (event.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length;
          choices[next]?.focus();
        }
      }}>{items.map(item => <ControlHint key={item.id} reason={item.disabled ? item.reason || "" : ""}>
        <button type="button" role="menuitem" disabled={item.disabled} className={item.danger ? "danger" : undefined} aria-busy={item.pending || undefined}
          onClick={async () => { if (!item.keepOpen) setOpen(false); try {await item.onSelect();} finally {if (item.keepOpen) setOpen(false);} }}>{item.icon && <Icon name={item.icon}/>}<span>{item.label}</span></button>
      </ControlHint>)}</div>, document.body)}
  </span>;
}

export function CatalogItemMenu(props: {label: string; items: CatalogMenuItem[]}) {
  return <CatalogMenu {...props}/>;
}

export function CatalogAddMenu(props: {label: string; items: CatalogMenuItem[]}) {
  return <CatalogMenu {...props} add/>;
}
