import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

interface PendingDrag {
  id: string;
  pointer: number;
  originX: number;
  originY: number;
  x: number;
  y: number;
  active: boolean;
  source: HTMLElement;
  title: string;
}

/** Internal moves stay in the webview: they do not depend on native file drag APIs. */
export function useChatProjectDrag({enabled, onDrop, contextKey}: {
  enabled: boolean;
  onDrop: (chatId: string, projectId: string) => void;
  contextKey?: string | null;
}) {
  const callbacks = useRef({enabled, onDrop});
  callbacks.current = {enabled, onDrop};
  const pending = useRef<PendingDrag | null>(null);
  const suppressClick = useRef(false);
  const cancelledPointer = useRef<number | null>(null);
  const [preview, setPreview] = useState<{id: string; title: string; width: number} | null>(null);
  const previewRef = useRef<HTMLDivElement>(null);
  const [targetId, setTargetId] = useState<string | null>(null);

  const positionPreview = () => {
    const drag = pending.current, element = previewRef.current;
    if (!drag?.active || !element) return;
    const bounds = element.getBoundingClientRect();
    const x = Math.max(8, Math.min(drag.x + 12, innerWidth - bounds.width - 8));
    const y = Math.max(8, Math.min(drag.y + 12, innerHeight - bounds.height - 8));
    const scale = window.devicePixelRatio || 1;
    element.style.transform = `translate(${Math.round(x * scale) / scale}px, ${Math.round(y * scale) / scale}px)`;
  };
  // Place the portal before its first paint; subsequent movement updates only
  // this small DOM layer, not React state/the chat transcript on every frame.
  useLayoutEffect(positionPreview, [preview]);

  useEffect(() => {
    let frame = 0;
    let resetClick = 0;
    const findTarget = (drag: PendingDrag) => document.elementsFromPoint(drag.x, drag.y)
      .map(element => element.closest<HTMLElement>("[data-chat-project-id]"))
      .find(element => element && !element.hasAttribute("data-drop-disabled"))
      ?.dataset.chatProjectId ?? null;
    const tick = () => {
      const drag = pending.current;
      if (!drag?.active) return;
      if (!drag.source.isConnected || drag.source.closest("[inert]") || document.querySelector('[aria-modal="true"]') || !callbacks.current.enabled) { finish(false); return; }
      positionPreview();
      const sidebar = drag.source.closest<HTMLElement>(".agent-sidebar-scroll");
      if (sidebar) {
        const bounds = sidebar.getBoundingClientRect();
        if (drag.x >= bounds.left && drag.x <= bounds.right && drag.y >= bounds.top && drag.y <= bounds.bottom) {
          const edge = 36;
          const delta = drag.y < bounds.top + edge ? -Math.min(12, (bounds.top + edge - drag.y) / 3)
            : drag.y > bounds.bottom - edge ? Math.min(12, (drag.y - bounds.bottom + edge) / 3) : 0;
          if (delta) sidebar.scrollTop += delta;
        }
      }
      setTargetId(findTarget(drag));
      frame = requestAnimationFrame(tick);
    };
    const finish = (commit: boolean) => {
      const drag = pending.current;
      if (!drag) return;
      pending.current = null;
      cancelAnimationFrame(frame);
      const project = drag.active && commit && callbacks.current.enabled ? findTarget(drag) : null;
      if (drag.source.hasPointerCapture(drag.pointer)) drag.source.releasePointerCapture(drag.pointer);
      delete document.body.dataset.chatDragging;
      setPreview(null);
      setTargetId(null);
      // Pointerup is immediately followed by click. A completed move must not open its source chat.
      clearTimeout(resetClick);
      cancelledPointer.current = drag.active && !commit ? drag.pointer : null;
      if (cancelledPointer.current === null) resetClick = window.setTimeout(() => { suppressClick.current = false; }, 0);
      if (project) callbacks.current.onDrop(drag.id, project);
    };
    const move = (event: PointerEvent) => {
      const drag = pending.current;
      if (!drag || drag.pointer !== event.pointerId) return;
      drag.x = event.clientX;
      drag.y = event.clientY;
      if (!drag.active && Math.hypot(drag.x - drag.originX, drag.y - drag.originY) >= 6) {
        drag.active = true;
        suppressClick.current = true;
        setPreview({id: drag.id, title: drag.title, width: drag.source.closest(".agent-session-row")?.getBoundingClientRect().width || drag.source.getBoundingClientRect().width});
        document.body.dataset.chatDragging = "true";
        frame = requestAnimationFrame(tick);
      }
      if (drag.active) event.preventDefault();
    };
    const up = (event: PointerEvent) => {
      const drag = pending.current;
      if (drag?.pointer === event.pointerId) { drag.x = event.clientX; drag.y = event.clientY; finish(true); }
      else if (cancelledPointer.current === event.pointerId) {
        cancelledPointer.current = null;
        clearTimeout(resetClick);
        resetClick = window.setTimeout(() => { suppressClick.current = false; }, 0);
      }
    };
    const lostCapture = (event: PointerEvent) => { if (pending.current?.pointer === event.pointerId) finish(false); };
    const cancel = () => finish(false);
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") finish(false); };
    window.addEventListener("pointermove", move, {capture: true, passive: false});
    window.addEventListener("pointerup", up, true);
    window.addEventListener("pointercancel", cancel, true);
    window.addEventListener("lostpointercapture", lostCapture, true);
    window.addEventListener("blur", cancel);
    window.addEventListener("keydown", key);
    return () => {
      clearTimeout(resetClick);
      finish(false);
      window.removeEventListener("pointermove", move, true);
      window.removeEventListener("pointerup", up, true);
      window.removeEventListener("pointercancel", cancel, true);
      window.removeEventListener("lostpointercapture", lostCapture, true);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("keydown", key);
    };
  }, [contextKey]);

  return {
    draggedId: preview?.id ?? null, targetId, preview, previewRef,
    start(event: ReactPointerEvent<HTMLButtonElement>, id: string, title: string) {
      if (!callbacks.current.enabled || !event.isPrimary || event.button !== 0 || event.pointerType === "touch") return;
      suppressClick.current = false;
      cancelledPointer.current = null;
      pending.current = {id, pointer: event.pointerId, originX: event.clientX, originY: event.clientY,
        x: event.clientX, y: event.clientY, active: false, source: event.currentTarget, title};
      event.currentTarget.setPointerCapture(event.pointerId);
    },
    // Keyboard and accessibility activations are independent of a held/cancelled
    // mouse gesture; a pointer-generated click has a nonzero detail.
    consumeClick(event: {detail: number}) { return event.detail !== 0 && suppressClick.current; },
  };
}
