import {
  Children,
  isValidElement,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { useOverlayPosition } from "./overlays";
import { scrollbarControlsTarget } from "./CapturedScrollbars";

type Option = {
  value: string;
  label: string;
  disabled: boolean;
  description?: string;
};
function optionLabel(children: ReactNode): string {
  return Children.toArray(children)
    .map((child) =>
      typeof child === "string" || typeof child === "number"
        ? String(child)
        : isValidElement<{ children?: ReactNode }>(child)
        ? optionLabel(child.props.children)
        : ""
    )
    .join("");
}
export function Select({
  id,
  value,
  onChange,
  children,
  disabled = false,
  className = "",
  menuClassName = "",
  fitContent = false,
  optionDescriptions,
  "aria-label": label,
  "aria-describedby": describedBy,
  name,
}: {
  id?: string;
  value: string | number;
  onChange: (event: { target: { value: string } }) => void;
  children: ReactNode;
  disabled?: boolean;
  className?: string;
  menuClassName?: string;
  fitContent?: boolean;
  optionDescriptions?: Record<string, string>;
  "aria-label"?: string;
  "aria-describedby"?: string;
  name?: string;
}) {
  const listId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const search = useRef({ text: "", time: 0 });
  const options: Option[] = Children.toArray(children)
    .filter(isValidElement)
    .map((child) => {
      const props = (
        child as React.ReactElement<{
          value?: string | number;
          children?: ReactNode;
          disabled?: boolean;
        }>
      ).props;
      const text = optionLabel(props.children);
      return {
        value: String(props.value ?? text),
        label: text,
        disabled: !!props.disabled,
        description: optionDescriptions?.[String(props.value ?? text)],
      };
    });
  const selected = options.findIndex(
    (option) => option.value === String(value)
  );
  const last = options.reduce(
    (found, option, index) => (option.disabled ? found : index),
    -1
  );
  const position = useOverlayPosition(
    trigger,
    list,
    open,
    "bottom",
    "start",
    !fitContent,
    undefined,
    fitContent,
    320
  );
  const first = options.findIndex((option) => !option.disabled);
  const show = () => {
    if (!disabled) {
      setActive(selected >= 0 ? selected : Math.max(0, first));
      setOpen(true);
    }
  };
  const choose = (index: number) => {
    const option = options[index];
    if (!option || option.disabled) return;
    onChange({ target: { value: option.value } });
    setOpen(false);
    trigger.current?.focus();
  };
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !trigger.current?.contains(target) &&
        !list.current?.contains(target) &&
        !scrollbarControlsTarget(event.target, list.current)
      )
        setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [open]);
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);
  useEffect(() => {
    if (open)
      document
        .getElementById(`${listId}-${active}`)
        ?.scrollIntoView({ block: "nearest" });
  }, [open, active, listId]);
  const move = (direction: number) => {
    let next = active;
    for (let count = 0; count < options.length; count++) {
      next = (next + direction + options.length) % options.length;
      if (!options[next].disabled) {
        setActive(next);
        return;
      }
    }
  };
  const keyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "Tab") {
      setOpen(false);
      return;
    }
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      return;
    }
    if (
      ["ArrowDown", "ArrowUp", "Enter", " ", "Home", "End"].includes(event.key)
    ) {
      event.preventDefault();
      if (!open) {
        show();
        if (event.key === "Home") setActive(Math.max(0, first));
        if (event.key === "End") setActive(last);
        return;
      }
      if (event.key === "ArrowDown" || event.key === "ArrowUp")
        move(event.key === "ArrowDown" ? 1 : -1);
      else if (event.key === "Enter" || event.key === " ") choose(active);
      else setActive(event.key === "Home" ? Math.max(0, first) : last);
      return;
    }
    if (
      event.key.length === 1 &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      event.preventDefault();
      const now = Date.now();
      search.current.text =
        now - search.current.time > 600
          ? event.key
          : search.current.text + event.key;
      search.current.time = now;
      const query = search.current.text.toLocaleLowerCase();
      const match = options.findIndex(
        (option) =>
          !option.disabled && option.label.toLocaleLowerCase().startsWith(query)
      );
      if (match >= 0) {
        if (!open) setOpen(true);
        setActive(match);
      }
    }
  };
  return (
    <>
      <button
        ref={trigger}
        type="button"
        id={id}
        role="combobox"
        className={`select-trigger ${className}`}
        disabled={disabled}
        aria-label={label}
        aria-describedby={describedBy}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open ? `${listId}-${active}` : undefined}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={keyDown}
        onBlur={() => setOpen(false)}
      >
        <span>{options[selected]?.label || "Choose an option"}</span>
        <Icon name="chevronDown" />
      </button>
      {name && (
        <input type="hidden" name={name} value={value} disabled={disabled} />
      )}
      {open &&
        createPortal(
          <div
            ref={list}
            id={listId}
            role="listbox"
            aria-label={
              label ||
              (id
                ? document.querySelector(`label[for="${CSS.escape(id)}"]`)
                    ?.textContent || undefined
                : undefined)
            }
            className={`select-menu ${
              fitContent ? "select-menu-fit-content" : ""
            } ${menuClassName}`}
            data-side={position?.side}
            style={{
              top: position?.top ?? 0,
              left: position?.left ?? 0,
              width: fitContent ? "max-content" : position?.width,
              minWidth: position?.minWidth,
              maxWidth: fitContent ? "calc(100vw - 24px)" : undefined,
              maxHeight: Math.min(position?.maxHeight ?? 320, 320),
              visibility: position?.visible ? "visible" : "hidden",
            }}
          >
            {options.map((option, index) => (
              <div
                key={`${option.value}-${index}`}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={option.value === String(value)}
                aria-disabled={option.disabled || undefined}
                className={`select-option ${active === index ? "active" : ""} ${
                  option.value === String(value) ? "selected" : ""
                }`}
                onPointerMove={() => {
                  if (!option.disabled) setActive(index);
                }}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => choose(index)}
              >
                <span>
                  {option.label}
                  {option.description && (
                    <small className="select-option-description">
                      {option.description}
                    </small>
                  )}
                </span>
                {option.value === String(value) && <Icon name="check" />}
              </div>
            ))}
          </div>,
          document.body
        )}
    </>
  );
}
