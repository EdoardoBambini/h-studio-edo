import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { useOverlayPosition } from "./overlays";

export interface ChatModelOption {
  alias: string;
  label: string;
  efforts: string[];
  defaultEffort?: string | null;
}

export function ChatModelPicker({
  options,
  value,
  effort,
  disabled,
  onSelect,
}: {
  options: ChatModelOption[];
  value: string;
  effort: string | null;
  disabled: boolean;
  onSelect: (alias: string, effort: string | null) => void;
}) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState<string | null>(null);
  const selected = options.find((option) => option.alias === value);
  const position = useOverlayPosition(trigger, menu, open, "top", "start");
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  const choose = (alias: string, nextEffort: string | null) => {
    close();
    onSelect(alias, nextEffort);
  };
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!trigger.current?.contains(target) && !menu.current?.contains(target))
        setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    const frame = requestAnimationFrame(() =>
      menu.current
        ?.querySelector<HTMLButtonElement>('[aria-checked="true"],button')
        ?.focus()
    );
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      cancelAnimationFrame(frame);
    };
  }, [open]);
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
    if (event.key === "Tab") {
      setOpen(false);
      trigger.current?.focus();
    }
    if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      const buttons = Array.from(
        menu.current?.querySelectorAll<HTMLButtonElement>(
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
          : (current + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) %
            buttons.length;
      buttons[next]?.focus();
    }
  };
  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="chat-model-trigger"
        aria-label="Chat model"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        disabled={disabled}
        onClick={() => {
          setExpanded(null);
          setOpen((value) => !value);
        }}
        onKeyDown={(event) => {
          if (
            !open &&
            ["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)
          ) {
            event.preventDefault();
            setOpen(true);
          }
        }}
      >
        <span>{selected?.label || value}</span>
        {effort && <small>{effort}</small>}
        <Icon name="chevronDown" />
      </button>
      {open &&
        createPortal(
          <div
            ref={menu}
            id={id}
            className="chat-model-menu"
            role="menu"
            aria-label="Models and reasoning"
            onKeyDown={keys}
            style={{
              top: position?.top ?? 0,
              left: position?.left ?? 0,
              maxHeight: position?.maxHeight,
              visibility: position?.visible ? "visible" : "hidden",
            }}
          >
            {options.map((option) => (
              <div key={option.alias}>
                <div className="chat-model-menu-row">
                  <button
                    role="menuitemradio"
                    aria-checked={option.alias === value}
                    onClick={() =>
                      choose(
                        option.alias,
                        option.alias === value ? effort : null
                      )
                    }
                  >
                    <span>{option.label}</span>
                    {option.alias === value && <Icon name="check" />}
                  </button>
                  {option.efforts.length > 0 && (
                    <button
                      className="chat-reasoning-toggle"
                      aria-label={`Reasoning for ${option.label}`}
                      aria-expanded={expanded === option.alias}
                      onClick={() =>
                        setExpanded(
                          expanded === option.alias ? null : option.alias
                        )
                      }
                    >
                      <Icon name="chevron" />
                    </button>
                  )}
                </div>
                {expanded === option.alias && (
                  <div
                    className="chat-reasoning-options"
                    role="group"
                    aria-label={`Reasoning for ${option.label}`}
                  >
                    {[null, ...option.efforts].map((level) => (
                      <button
                        key={level || "default"}
                        role="menuitemradio"
                        aria-checked={
                          option.alias === value && effort === level
                        }
                        onClick={() => choose(option.alias, level)}
                      >
                        <span>
                          {level ||
                            (option.defaultEffort
                              ? `Default · ${option.defaultEffort}`
                              : "Model default")}
                        </span>
                        {option.alias === value && effort === level && (
                          <Icon name="check" />
                        )}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            ))}
          </div>,
          document.body
        )}
    </>
  );
}
