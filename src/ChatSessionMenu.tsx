import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { ControlHint } from "./ui";

export function ChatSessionMenu({
  x,
  y,
  busy,
  active,
  onClose,
  onRename,
  onDelete,
}: {
  x: number;
  y: number;
  busy: boolean;
  active: boolean;
  onClose: () => void;
  onRename: () => void;
  onDelete: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const [position, setPosition] = useState({ left: x, top: y });
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const update = () => {
      const bounds = node.getBoundingClientRect();
      setPosition({
        left: Math.max(12, Math.min(x, innerWidth - bounds.width - 12)),
        top: Math.max(12, Math.min(y, innerHeight - bounds.height - 12)),
      });
    };
    update();
    node.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const outside = (event: PointerEvent) => {
      if (!node.contains(event.target as Node)) close.current();
    };
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", update);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", update);
    };
  }, [x, y]);
  return createPortal(
    <div
      ref={ref}
      role="menu"
      aria-label="Chat actions"
      className="agent-chat-menu"
      style={position}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
        if (event.key === "Tab") onClose();
        if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
          event.preventDefault();
          const buttons = Array.from(
            ref.current?.querySelectorAll<HTMLButtonElement>(
              "button:not(:disabled)"
            ) || []
          );
          const current = buttons.indexOf(
            document.activeElement as HTMLButtonElement
          );
          const next =
            event.key === "Home"
              ? 0
              : event.key === "End"
              ? buttons.length - 1
              : (current +
                  (event.key === "ArrowDown" ? 1 : -1) +
                  buttons.length) %
                buttons.length;
          buttons[next]?.focus();
        }
      }}
    >
      <button type="button" role="menuitem" disabled={busy} onClick={onRename}>
        <Icon name="edit" />
        <span>Rename</span>
      </button>
      <ControlHint
        reason={
          active
            ? "Stop this chat’s current turn before deleting it."
            : busy
            ? "Wait for the current action."
            : ""
        }
      >
        <button
          type="button"
          role="menuitem"
          className="danger"
          disabled={busy || active}
          onClick={onDelete}
        >
          <Icon name="trash" />
          <span>Delete chat</span>
        </button>
      </ControlHint>
    </div>,
    document.body
  );
}
