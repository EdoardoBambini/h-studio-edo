import { useLayoutEffect, useRef, type HTMLAttributes, type KeyboardEvent } from "react";
import "./tabs.css";

const selected = ':scope > button:is([aria-selected="true"], [aria-pressed="true"])';

/** One shared rail; callers retain their own selection, panels and actions. */
export function Tabs({as: Container = "div", className = "", children, onKeyDown, ...attributes}: HTMLAttributes<HTMLElement> & {as?: "div" | "nav"}) {
  const rail = useRef<HTMLElement | null>(null);
  const highlight = useRef<HTMLSpanElement | null>(null);
  const initialized = useRef(false);

  useLayoutEffect(() => {
    const root = rail.current, marker = highlight.current;
    if (!root || !marker) return;
    let disposed = false;
    const tabOrder = new Map<HTMLButtonElement, string | null>();
    const measure = () => {
      if (disposed) return;
      const active = root.querySelector<HTMLButtonElement>(selected);
      const buttons = [...root.querySelectorAll<HTMLButtonElement>(":scope > button")];
      if (root.getAttribute("role") === "tablist") {
        const focusable = active || buttons.find(button => !button.disabled);
        for (const button of buttons) {
          if (!tabOrder.has(button)) tabOrder.set(button, button.getAttribute("tabindex"));
          button.tabIndex = button === focusable ? 0 : -1;
        }
      }
      if (!active || !root.clientWidth || !active.getClientRects().length) {
        marker.style.visibility = "hidden";
        return;
      }
      const bounds = root.getBoundingClientRect(), item = active.getBoundingClientRect();
      const left = item.left - bounds.left + root.scrollLeft - root.clientLeft;
      const top = item.top - bounds.top + root.scrollTop - root.clientTop;
      if (!initialized.current) marker.style.transition = "none";
      Object.assign(marker.style, {width: `${item.width}px`, height: `${item.height}px`, top: `${top}px`, transform: `translateX(${left}px)`, visibility: "visible"});
      if (!initialized.current) {
        // Commit the first position before enabling motion, without a timer or
        // an initial highlight travelling in from the edge of the rail.
        marker.getBoundingClientRect();
        marker.style.removeProperty("transition");
        initialized.current = true;
      }
      const inset = parseFloat(getComputedStyle(root).paddingLeft) || 0;
      const visibleLeft = bounds.left + root.clientLeft + inset;
      const visibleRight = bounds.left + root.clientLeft + root.clientWidth - inset;
      if (item.left < visibleLeft) root.scrollLeft += item.left - visibleLeft;
      else if (item.right > visibleRight) root.scrollLeft += item.right - visibleRight;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    for (const button of root.querySelectorAll(":scope > button")) observer.observe(button);
    document.fonts.ready.then(measure);
    document.fonts.addEventListener("loadingdone", measure);
    return () => {
      disposed = true;
      observer.disconnect();
      document.fonts.removeEventListener("loadingdone", measure);
      for (const [button, original] of tabOrder) {
        if (original === null) button.removeAttribute("tabindex");
        else button.setAttribute("tabindex", original);
      }
    };
  }, [children, attributes.role]);

  const navigate = (event: KeyboardEvent<HTMLElement>) => {
    onKeyDown?.(event);
    const root = rail.current;
    if (event.defaultPrevented || !root || attributes.role !== "tablist" ||
      !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    const buttons = [...root.querySelectorAll<HTMLButtonElement>(':scope > button:not(:disabled):not([aria-disabled="true"])')];
    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (current < 0 || !buttons.length) return;
    event.preventDefault();
    const direction = getComputedStyle(root).direction === "rtl" ? -1 : 1;
    const step = event.key === "ArrowRight" ? direction : -direction;
    const index = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : (current + step + buttons.length) % buttons.length;
    buttons[index].focus({preventScroll: true});
    buttons[index].click();
  };

  return <Container {...attributes} ref={element => { rail.current = element; }} className={`tabs ${className}`.trim()} onKeyDown={navigate}>
    <span ref={highlight} className="tabs-highlight" aria-hidden="true" />
    {children}
  </Container>;
}
