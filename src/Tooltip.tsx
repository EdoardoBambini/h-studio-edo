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
}: {
  content: string;
  children: ReactNode;
  focusable?: boolean;
  className?: string;
  side?: OverlaySide;
}) {
  const id = useId();
  const anchor = useRef<HTMLSpanElement>(null);
  const floating = useRef<HTMLDivElement>(null);
  const delay = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [open, setOpen] = useState(false);
  const focused = useRef(false);
  const position = useOverlayPosition(anchor, floating, open, side);
  const cancelDelay = () => {
    clearTimeout(delay.current);
  };
  const show = () => {
    cancelDelay();
    delay.current = setTimeout(() => setOpen(true), 300);
  };
  const hide = () => {
    cancelDelay();
    delay.current = setTimeout(() => {
      if (!focused.current) setOpen(false);
    }, 100);
  };
  useEffect(() => () => clearTimeout(delay.current), []);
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
            [children.props["aria-describedby"], open ? id : ""]
              .filter(Boolean)
              .join(" ") || undefined,
        })
      : children;
  return (
    <>
      <span
        ref={anchor}
        className={`tooltip-trigger ${className}`}
        tabIndex={focusable ? 0 : undefined}
        aria-describedby={focusable && open ? id : undefined}
        onPointerEnter={show}
        onPointerLeave={hide}
        onFocusCapture={() => {
          focused.current = true;
          cancelDelay();
          setOpen(true);
        }}
        onBlurCapture={(event) => {
          if (
            !event.currentTarget.contains(event.relatedTarget as Node | null)
          ) {
            focused.current = false;
            cancelDelay();
            setOpen(false);
          }
        }}
      >
        {described}
      </span>
      {open &&
        createPortal(
          <div
            ref={floating}
            id={id}
            role="tooltip"
            className="floating-tooltip"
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
