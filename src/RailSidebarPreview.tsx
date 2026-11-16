import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type FocusEvent as ReactFocusEvent, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { mainPage, type AppLocation, type AppPage } from "./lib/navigation";
import type { ImageCatalogEntry, ScannedModel, Settings } from "./lib/types";
import { RailSidebarContent, useRailSidebarData, type SidebarPreviewSelection } from "./RailSidebarContent";
export type { SidebarPreviewSelection } from "./RailSidebarContent";
import "./rail-sidebar-preview.css";

interface PreviewTarget { page: AppPage; anchor: HTMLButtonElement; focus: boolean }
// Matches the shared section-sidebar transition in ui-surfaces.css.
const SIDEBAR_EXIT_MS = 180;

/** Hover reads sidebar indexes without mounting a destination workspace. */
export function useRailSidebarPreview(enabled: boolean) {
  const [state, setState] = useState<{target: PreviewTarget | null; open: boolean}>({target:null, open:false});
  const current = useRef(state); current.current = state;
  const available = useRef(enabled); available.current = enabled;
  const leaveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const exitTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const restoringFocus = useRef(false);
  const keyboard = useRef(false);
  const pointer = useRef<{anchor: HTMLButtonElement | null; preview: boolean}>({anchor:null, preview:false});
  const clearLeave = useCallback(() => clearTimeout(leaveTimer.current), []);
  const remove = useCallback(() => {
    clearLeave(); clearTimeout(exitTimer.current);
    pointer.current = {anchor:null,preview:false};
    current.current = {target:null,open:false}; setState(current.current);
  }, [clearLeave]);
  const close = useCallback(() => {
    clearLeave();
    if (!current.current.target || !current.current.open) return;
    clearTimeout(exitTimer.current);
    pointer.current = {anchor:null,preview:false};
    current.current = {...current.current,open:false}; setState(current.current);
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    exitTimer.current = setTimeout(remove, reduced ? 0 : SIDEBAR_EXIT_MS);
  }, [clearLeave, remove]);
  const keep = useCallback((fromKeyboard?: boolean) => {
    if (document.querySelector('[role="dialog"]')) { close(); return; }
    clearLeave();
    if (fromKeyboard === false) pointer.current.preview = true;
    if (fromKeyboard !== undefined) keyboard.current = fromKeyboard;
    if (available.current && current.current.target && !current.current.open) {
      clearTimeout(exitTimer.current);
      current.current = {...current.current,open:true}; setState(current.current);
    }
  }, [clearLeave, close]);
  const leave = useCallback(() => {
    clearLeave();
    leaveTimer.current = setTimeout(() => {
      if (document.querySelector('[role="dialog"]')) { close(); return; }
      // Navigation may focus a heading/composer while the pointer has not moved.
      // Blur alone must not dismiss the surface that the pointer still owns.
      const hovered = pointer.current.preview || (pointer.current.anchor !== null
        && pointer.current.anchor === current.current.target?.anchor);
      if (!hovered && (!keyboard.current || !document.activeElement?.closest(".rail-sidebar-preview"))) close();
    }, 140);
  }, [clearLeave, close]);
  const leavePreview = useCallback(() => {
    pointer.current.preview = false;
    leave();
  }, [leave]);
  const dismiss = useCallback((anchor: HTMLButtonElement) => {
    close();
    restoringFocus.current = true;
    anchor.focus({preventScroll:true});
    restoringFocus.current = false;
  }, [close]);
  const replaceWithSidebar = useCallback((page: AppPage) => {
    const matching = current.current.open && !!current.current.target && mainPage(current.current.target.page) === mainPage(page);
    remove();
    return matching;
  }, [remove]);
  useEffect(() => { if (!enabled) remove(); }, [enabled, remove]);
  useEffect(() => () => { clearTimeout(leaveTimer.current); clearTimeout(exitTimer.current); }, []);
  const show = (page: AppPage, anchor: HTMLButtonElement, focus = false) => {
    if (!enabled || document.querySelector('[role="dialog"]')) return;
    clearLeave(); clearTimeout(exitTimer.current); keyboard.current = focus;
    if (current.current.target?.anchor !== anchor) pointer.current.preview = false;
    if (!focus) pointer.current.anchor = anchor;
    current.current = {target:{page,anchor,focus},open:true}; setState(current.current);
  };
  return {target:state.target, open:state.open, close, dismiss, keep, leave, leavePreview, replaceWithSidebar,
    triggerProps: (page: AppPage) => ({
      onPointerEnter: (event: ReactPointerEvent<HTMLButtonElement>) => {
        if (event.pointerType !== "touch") show(page,event.currentTarget);
      },
      onPointerLeave: (event: ReactPointerEvent<HTMLButtonElement>) => {
        if (pointer.current.anchor === event.currentTarget) pointer.current.anchor = null;
        leave();
      },
      onFocus: (event: ReactFocusEvent<HTMLButtonElement>) => {
        if (!restoringFocus.current && !event.currentTarget.hasAttribute("data-restoring-focus") && event.currentTarget.matches(":focus-visible")) show(page,event.currentTarget,true);
      },
      onBlur: leave,
      onKeyDown: (event: ReactKeyboardEvent<HTMLButtonElement>) => {
        if (enabled && event.key === "ArrowRight") {event.preventDefault();show(page,event.currentTarget,true);}
        if (event.key === "Escape") close();
      },
    }),
  };
}

export function RailSidebarPreview({target, open, native, location, settings, models, imageModels, onSelect, onClose, onDismiss, onKeep, onLeave, onPointerLeave}: {
  target: PreviewTarget | null;
  open: boolean;
  native: boolean;
  location: AppLocation;
  settings: Settings;
  models: ScannedModel[];
  imageModels: ImageCatalogEntry[];
  onSelect: (selection: SidebarPreviewSelection) => void;
  onClose: () => void;
  onDismiss: (anchor: HTMLButtonElement) => void;
  onKeep: (fromKeyboard?: boolean) => void;
  onLeave: () => void;
  onPointerLeave: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const data = useRailSidebarData(target?.page,native);
  const [position, setPosition] = useState({left:56,top:48,height:400});
  const [expanded, setExpanded] = useState(false);
  const present = !!target;
  useLayoutEffect(() => {
    if (!present) {setExpanded(false);return;}
    if (!open) {setExpanded(false);return;}
    // Commit the collapsed geometry once; changing the hovered page while the
    // preview is already present leaves this transition untouched.
    host.current?.getBoundingClientRect();
    const frame = requestAnimationFrame(() => setExpanded(true));
    return () => cancelAnimationFrame(frame);
  }, [present,open]);
  useLayoutEffect(() => {
    if (!target) return;
    const rail = target.anchor.closest(".app-rail") || target.anchor;
    // The workspace shell stays still while a destination page animates in.
    const content = document.querySelector(".main");
    const measure = () => {
      const bounds = rail.getBoundingClientRect(), workspace = content?.getBoundingClientRect();
      const top = workspace?.top ?? bounds.top;
      setPosition({left:bounds.right,top,height:Math.max(0,(workspace?.bottom ?? bounds.bottom) - top)});
    };
    measure();
    const observer = new ResizeObserver(measure);observer.observe(rail);
    if (content) observer.observe(content);
    window.addEventListener("resize",measure);
    const outside = (event: PointerEvent) => {
      if (!host.current?.contains(event.target as Node) && !rail.contains(event.target as Node)) onClose();
    };
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();onDismiss(target.anchor);
    };
    document.addEventListener("pointerdown",outside,true);
    document.addEventListener("keydown",key);
    window.addEventListener("blur",onClose);
    return () => {
      observer.disconnect();window.removeEventListener("resize",measure);
      document.removeEventListener("pointerdown",outside,true);
      document.removeEventListener("keydown",key);window.removeEventListener("blur",onClose);
    };
  }, [target?.anchor,mainPage(location.page),onClose,onDismiss]);
  useLayoutEffect(() => {
    if (target?.focus && expanded && open) host.current?.querySelector<HTMLButtonElement>("button")?.focus({preventScroll:true});
  }, [target,expanded,open]);
  if (!target) return null;
  const title = target.page === "agent" ? "hChat" : target.page === "library" ? "Models"
    : target.page === "integrations" ? "Extensions" : target.page === "help" ? "User manual" : target.page === "settings" ? "Settings" : "Home";
  return createPortal(<div ref={host} className="rail-sidebar-preview" aria-label={`${title} sidebar preview`}
    data-focus-return-to={target.anchor.id}
    data-expanded={expanded} aria-hidden={!open || undefined} inert={!open}
    style={position} onPointerEnter={() => onKeep(false)} onPointerLeave={onPointerLeave}
    onPointerDownCapture={() => onKeep(false)}
    onFocusCapture={() => onKeep()}
    onKeyDownCapture={event => {if (event.key !== "Escape") onKeep(true);}}
    onBlur={event => {if (!event.currentTarget.contains(event.relatedTarget)) onLeave();}}>
    <RailSidebarContent page={target.page} native={native} data={data} location={location} settings={settings}
      models={models} imageModels={imageModels} onSelect={onSelect}/>
  </div>,document.querySelector(".app") || document.body);
}
