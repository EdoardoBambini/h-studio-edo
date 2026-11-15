import { useEffect, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { useOverlayPosition } from "./overlays";

const EVENT = "h-studio-field-error";
type FieldTarget = string | HTMLElement;
export function reportFieldError(field: FieldTarget, message: string) {
  window.dispatchEvent(new CustomEvent(EVENT, {detail: {field, message}}));
}
export function clearFieldError(field?: HTMLElement | null) {
  window.dispatchEvent(new CustomEvent(`${EVENT}-clear`, {detail: field}));
}
/** One validation surface for native forms and the browser chat, outside clipped panels. */
export function FieldErrors() {
  const [issue, setIssue] = useState<{target: HTMLElement; message: string} | null>(null);
  const anchor = useRef<HTMLElement | null>(null);
  const popup = useRef<HTMLDivElement>(null);
  anchor.current = issue?.target ?? null;
  const position = useOverlayPosition(anchor, popup, !!issue, "bottom", "center", false,
    issue ? `${issue.target.id || issue.target.getAttribute("aria-label")}:${issue.message}` : "");
  useEffect(() => {
    let frame = 0;
    const show = (field: FieldTarget, message: string) => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const target = typeof field === "string" ? document.getElementById(field) : field;
        if (!target?.isConnected || !message.trim()) return;
        for (let parent = target.parentElement; parent; parent = parent.parentElement) {
          if (parent.classList.contains("disclosure") && parent.dataset.expanded === "false")
            parent.querySelector<HTMLButtonElement>(":scope > .disclosure-trigger")?.click();
        }
        target.scrollIntoView({block: "nearest", inline: "nearest"});
        setIssue({target, message});
      });
    };
    const requested = (event: Event) => {
      const {field, message} = (event as CustomEvent<{field: FieldTarget; message: string}>).detail;
      show(field, message);
    };
    const invalid = (event: Event) => {
      if (!(event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement)) return;
      event.preventDefault();
      show(event.target, event.target.validationMessage);
    };
    window.addEventListener(EVENT, requested);
    document.addEventListener("invalid", invalid, true);
    const blurred = (event: FocusEvent) => {
      if ((event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) && !event.target.validity.valid)
        show(event.target, event.target.validationMessage);
    };
    document.addEventListener("focusout", blurred);
    const cleared = (event: Event) => {
      cancelAnimationFrame(frame);
      const field = (event as CustomEvent<HTMLElement | null>).detail;
      setIssue(current => !field || (current && field.contains(current.target)) ? null : current);
    };
    const edited = () => cancelAnimationFrame(frame);
    window.addEventListener(`${EVENT}-clear`, cleared);
    document.addEventListener("input", edited, true);
    return () => { cancelAnimationFrame(frame); window.removeEventListener(EVENT, requested); window.removeEventListener(`${EVENT}-clear`, cleared); document.removeEventListener("invalid", invalid, true); document.removeEventListener("focusout", blurred); document.removeEventListener("input", edited, true); };
  }, []);
  useEffect(() => {
    if (!issue) return;
    const target = issue.target;
    const previous = target.getAttribute("aria-invalid");
    const previousError = target.getAttribute("aria-errormessage");
    target.setAttribute("aria-invalid", "true");
    target.setAttribute("aria-errormessage", "field-validation-error");
    const changed = (event: Event) => { if (target.contains(event.target as Node)) setIssue(null); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setIssue(null); } };
    const removed = new MutationObserver(() => { if (!target.isConnected || target.matches(":disabled") || target.closest("[inert]")) setIssue(null); });
    removed.observe(document.body, {childList: true, subtree: true, attributes: true, attributeFilter: ["disabled", "inert"]});
    document.addEventListener("input", changed, true); document.addEventListener("change", changed, true);
    document.addEventListener("keydown", key, true);
    return () => {
      removed.disconnect(); document.removeEventListener("input", changed, true); document.removeEventListener("change", changed, true); document.removeEventListener("keydown", key, true);
      if (previous === null) target.removeAttribute("aria-invalid"); else target.setAttribute("aria-invalid", previous);
      if (previousError === null) target.removeAttribute("aria-errormessage"); else target.setAttribute("aria-errormessage", previousError);
    };
  }, [issue]);
  if (!issue) return null;
  const rect = issue.target.getBoundingClientRect();
  const arrow = Math.max(14, Math.min((popup.current?.offsetWidth || 320) - 14, rect.left + rect.width / 2 - (position?.left || 0)));
  return createPortal(<div ref={popup} id="field-validation-error" role="alert" className="floating-tooltip surface-popover field-validation-error" data-side={position?.side}
    style={{top: position?.top ?? 0, left: position?.left ?? 0, maxWidth: position?.maxWidth, visibility: position?.visible ? "visible" : "hidden", "--field-error-arrow": `${arrow}px`} as CSSProperties}>
    {issue.message}
  </div>, document.body);
}
