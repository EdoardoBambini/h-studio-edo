import {
  cloneElement,
  isValidElement,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { useOverlayPosition, type OverlaySide } from "./overlays";

export function Tooltip({
  content,
  children,
  focusable = false,
  className = "",
  side = "top",
  keepMounted = false,
  hoverOnly = false,
}: {
  content: string;
  children: ReactNode;
  focusable?: boolean;
  className?: string;
  side?: OverlaySide;
  /** Preserve the trigger DOM while an optional hint appears/disappears. */
  keepMounted?: boolean;
  /** Inline labels inside an enabled control must not intercept touch selection. */
  hoverOnly?: boolean;
}) {
  const hasContent = !!content.trim();
  const id = useId();
  const anchor = useRef<HTMLSpanElement>(null);
  const floating = useRef<HTMLDivElement>(null);
  const delay = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [open, setOpen] = useState(false);
  const pointer = useRef({type: "mouse", x: 0, y: 0});
  const position = useOverlayPosition(anchor, floating, open, side);
  const cancelDelay = () => {
    clearTimeout(delay.current);
  };
  const show = () => {
    cancelDelay();
    if (!content.trim()) return;
    delay.current = setTimeout(() => setOpen(true), 300);
  };
  const hide = () => {
    cancelDelay();
    delay.current = setTimeout(() => setOpen(false), 100);
  };
  const dismiss = () => {
    cancelDelay();
    setOpen(false);
  };
  useEffect(() => () => clearTimeout(delay.current), []);
  useEffect(() => { if (!hasContent) dismiss(); }, [hasContent]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!anchor.current?.contains(target) && !floating.current?.contains(target)) dismiss();
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const dismiss = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        cancelDelay();
        setOpen(false);
      }
    };
    document.addEventListener("keydown", dismiss, true);
    return () => document.removeEventListener("keydown", dismiss, true);
  }, [open]);
  const described =
    isValidElement<{ "aria-describedby"?: string }>(children) && !focusable
      ? cloneElement(children, {
          "aria-describedby":
            [children.props["aria-describedby"], open && hasContent ? id : ""]
              .filter(Boolean)
              .join(" ") || undefined,
        })
      : children;
  if (!hasContent && !keepMounted) return <>{children}</>;
  return (
    <>
      <span
        ref={anchor}
        className={`tooltip-trigger ${className}`}
        tabIndex={focusable && hasContent ? 0 : undefined}
        aria-description={focusable && hasContent ? content : undefined}
        aria-describedby={focusable && hasContent && open ? id : undefined}
        onPointerEnter={(event) => { if (event.pointerType === "mouse") show(); }}
        onPointerLeave={(event) => { if (event.pointerType === "mouse") hide(); }}
        onPointerDownCapture={(event) => {
          pointer.current = {type: event.pointerType, x: event.clientX, y: event.clientY};
          cancelDelay();
          if (event.pointerType === "mouse") dismiss();
        }}
        onPointerUpCapture={(event) => {
          if (hoverOnly) return;
          if (!hasContent) return;
          if (!["touch", "pen"].includes(event.pointerType)) return;
          const target = anchor.current;
          const information = focusable || target?.querySelector(":disabled,[aria-disabled='true']") || !target?.querySelector("button,a,input,select,textarea,[role='button']");
          if (!information || Math.hypot(event.clientX - pointer.current.x, event.clientY - pointer.current.y) > 8) return;
          event.preventDefault();
          cancelDelay();
          setOpen(value => !value);
        }}
        onPointerCancel={dismiss}
        onClickCapture={() => { if (pointer.current.type === "mouse") dismiss(); }}
        onKeyDown={event => {
          if (focusable && hasContent && ["Enter", " "].includes(event.key)) {
            event.preventDefault(); cancelDelay(); setOpen(value => !value);
          }
        }}
      >
        {described}
      </span>
      {open && hasContent &&
        createPortal(
          <div
            ref={floating}
            id={id}
            role="tooltip"
            className="floating-tooltip surface-popover"
            data-side={position?.side}
            style={{
              top: position?.top ?? 0,
              left: position?.left ?? 0,
              maxHeight: position?.maxHeight,
              maxWidth: position?.maxWidth === undefined
                ? undefined
                : `min(320px, ${position.maxWidth}px)`,
              visibility: position?.visible ? "visible" : "hidden",
            }}
            onPointerEnter={() => {
              cancelDelay();
            }}
            onPointerLeave={hide}
          >
            {content}
          </div>,
          document.body,
        )}
    </>
  );
}
