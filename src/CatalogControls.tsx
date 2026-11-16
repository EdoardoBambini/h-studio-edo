import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./icons";
import { Button, ControlHint, PageHeading } from "./ui";
import { ActionMenu } from "./ActionMenu";
import "./catalog-controls.css";
import { menuSeparatorBefore, runMenuAction, showNativeActionMenu, type ActionMenuItem } from "./lib/actionMenu";

export function CatalogHeader({title, subtitle, query, onQueryChange, searchLabel, onSettings, settingsLabel = "Catalog settings", children}: {
  title: string; subtitle: string; query: string; onQueryChange: (value: string) => void;
  searchLabel: string; onSettings: () => void; settingsLabel?: string; children?: ReactNode;
}) {
  return <PageHeading title={title} description={subtitle} className="catalog-header" actionsClassName="catalog-header-actions">
      <div className="surface-inset search-field catalog-search"><Icon name="search"/><input type="search" value={query}
        aria-label={searchLabel} placeholder={searchLabel} maxLength={200} autoCorrect="off" autoCapitalize="none"
        spellCheck={false} autoComplete="off" onChange={event => onQueryChange(event.target.value)}/></div>
      <Button icon="settings" ariaLabel={settingsLabel} title={settingsLabel} onClick={onSettings}/>
      {children}
  </PageHeading>;
}

export function CatalogSectionHeading({title, children, description}: {title: string; children?: ReactNode; description?: ReactNode}) {
  return <div className="catalog-section-heading"><div><h2>{title}</h2>{description && <p className="catalog-section-status" role="status" aria-live="polite">{description}</p>}</div>{children}</div>;
}

export interface CatalogMenuItem {
  id: string; label: string; icon?: IconName; disabled?: boolean; reason?: string;
  danger?: boolean; separatorBefore?: boolean; keepOpen?: boolean; pending?: boolean; onSelect?: () => void | Promise<void>;
  items?: CatalogMenuItem[];
}
export function catalogMenuActions(items: readonly CatalogMenuItem[]): ActionMenuItem[] {
  return items.map(item => ({id:item.id, label:item.label, icon:item.icon, disabled:item.disabled,
    danger:item.danger, separatorBefore:item.separatorBefore, reason:item.reason, action:item.onSelect,
    ...(item.items ? {items:catalogMenuActions(item.items)} : {})}));
}
function CatalogMenu({label, items, add = false}: {label: string; items: CatalogMenuItem[]; add?: boolean}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null), menu = useRef<HTMLDivElement>(null);
  const initialFocus = useRef<"first" | "last">("first");
  const latestItems = useRef(items); latestItems.current = items;
  const [contextPosition, setContextPosition] = useState<{x:number;y:number} | null>(null);
  const [position, setPosition] = useState({left: 0, top: 0});
  useEffect(() => {
    if (add) return;
    const card = trigger.current?.closest(".catalog-entry");
    if (!card) return;
    const contextMenu = (event: Event) => {
      const pointer = event as MouseEvent;
      pointer.preventDefault(); pointer.stopPropagation(); setOpen(false);
      const bounds = card.getBoundingClientRect();
      const point = pointer.clientX || pointer.clientY ? {x:pointer.clientX,y:pointer.clientY} : {x:bounds.left+12,y:bounds.bottom};
      void showNativeActionMenu(catalogMenuActions(latestItems.current), point)
        .then(native => {if (!native) {setContextPosition(point);initialFocus.current="first";setOpen(true);}})
        .catch(error => window.dispatchEvent(new CustomEvent("hstudio-action-error", {detail:error instanceof Error ? error.message : String(error)})));
    };
    card.addEventListener("contextmenu", contextMenu);
    return () => card.removeEventListener("contextmenu", contextMenu);
  }, [add]);
  useLayoutEffect(() => {
    if (!open || !add) return;
    const node = menu.current, anchor = trigger.current;
    if (!node || !anchor) return;
    const update = () => {
      const bounds = anchor.getBoundingClientRect(), box = node.getBoundingClientRect();
      if (contextPosition) {
        setPosition({left:Math.max(8,Math.min(contextPosition.x,innerWidth-box.width-8)),top:Math.max(8,Math.min(contextPosition.y,innerHeight-box.height-8))});
        return;
      }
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
  }, [open, contextPosition]);
  return <span className={add ? "catalog-add-control" : "catalog-item-menu"} onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>
    <button ref={trigger} type="button" className={add ? "button primary catalog-add-trigger" : "button small icon-only"} aria-label={label} aria-haspopup="menu" aria-expanded={open}
      onClick={() => {setContextPosition(null);initialFocus.current = "first";setOpen(value => !value);}} onKeyDown={event => { if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault();setContextPosition(null);initialFocus.current = event.key === "ArrowUp" ? "last" : "first";setOpen(true); } }}>{add ? <><Icon name="plus"/><span>Add</span><span className="catalog-add-chevron" data-open={open}><Icon name="chevronDown"/></span></> : <Icon name="dots"/>}</button>
    {open && !add && <ActionMenu items={catalogMenuActions(items)} label={label}
      x={contextPosition?.x ?? trigger.current?.getBoundingClientRect().left ?? 8}
      y={contextPosition?.y ?? (trigger.current?.getBoundingClientRect().bottom ?? 2) + 6}
      trigger={contextPosition ? undefined : trigger.current} initialFocus={initialFocus.current} onClose={() => setOpen(false)}/>}
    {open && add && createPortal(<div ref={menu} className="surface-popover catalog-action-menu" role="menu" tabIndex={-1} aria-label={label} style={position}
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
      }}>{items.map((item, index) => <Fragment key={item.id}>{menuSeparatorBefore(items, index) && <div role="separator" className="catalog-menu-separator"/>}<ControlHint reason={item.disabled ? item.reason || "" : ""}>
        <button type="button" role="menuitem" disabled={item.disabled} className={item.danger ? "danger" : undefined} aria-busy={item.pending || undefined}
          onClick={async () => { if (!item.keepOpen) setOpen(false); await runMenuAction({...item, action: item.onSelect}); if (item.keepOpen) setOpen(false); }}>{item.icon && <Icon name={item.icon}/>}<span>{item.label}</span></button>
      </ControlHint></Fragment>)}</div>, document.body)}
  </span>;
}

export function CatalogItemMenu(props: {label: string; items: CatalogMenuItem[]}) {
  return <CatalogMenu {...props}/>;
}

export function CatalogAddMenu(props: {label: string; items: CatalogMenuItem[]}) {
  return <CatalogMenu {...props} add/>;
}
