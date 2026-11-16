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
import { Icon, type IconName } from "./icons";
import { useOverlayPosition } from "./overlays";
import { scrollbarControlsTarget } from "./CapturedScrollbars";
import { clearFieldError } from "./FieldErrors";

type Option = {
  value: string;
  label: string;
  disabled: boolean;
  hidden?: boolean;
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
  optionIcons,
  optionClassNames,
  "aria-label": label,
  "aria-describedby": describedBy,
  name,
  custom,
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
  optionIcons?: Record<string, IconName>;
  optionClassNames?: Record<string, string>;
  "aria-label"?: string;
  "aria-describedby"?: string;
  name?: string;
  custom?: {prefix?: string; suffix?: string; min?: number; max?: number; step?: number; placeholder?: string};
}) {
  const listId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const anchor = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [customMode, setCustomMode] = useState(false);
  const [customText, setCustomText] = useState(String(value));
  const emittedValue = useRef(String(value));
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
          hidden?: boolean;
        }>
      ).props;
      const text = optionLabel(props.children);
      return {
        value: String(props.value ?? text),
        label: text,
        disabled: !!props.disabled,
        hidden: !!props.hidden,
        description: optionDescriptions?.[String(props.value ?? text)],
      };
    });
  const known = options.some(option => option.value === String(value));
  const editing = !!custom && (customMode || !known);
  const customValue = "__h_studio_custom_value__";
  if (custom) options.push({value: customValue, label: "Custom…", disabled: false});
  const selected = options.findIndex(
    (option) => option.value === (editing ? customValue : String(value))
  );
  const last = options.reduce(
    (found, option, index) => (option.disabled || option.hidden ? found : index),
    -1
  );
  const position = useOverlayPosition(
    anchor,
    list,
    open,
    "bottom",
    "start",
    !fitContent,
    undefined,
    fitContent,
    320
  );
  const first = options.findIndex((option) => !option.disabled && !option.hidden);
  const show = () => {
    if (!disabled) {
      clearFieldError(anchor.current);
      setActive(selected >= 0 && !options[selected].hidden && !options[selected].disabled ? selected : Math.max(0, first));
      setOpen(true);
    }
  };
  const choose = (index: number) => {
    if (disabled) return;
    const option = options[index];
    if (!option || option.disabled || option.hidden) return;
    clearFieldError(anchor.current);
    if (option.value === customValue) {
      setCustomText(Number(value) >= (custom?.min ?? 0) ? String(value) : "");
      setCustomMode(true);
      requestAnimationFrame(() => input.current?.focus({preventScroll: true}));
    } else {
      setCustomMode(false);
      emittedValue.current = option.value;
      onChange({ target: { value: option.value } });
      requestAnimationFrame(() => trigger.current?.focus({preventScroll: true}));
    }
    setOpen(false);
  };
  useEffect(() => {
    if (String(value) !== emittedValue.current) setCustomMode(false);
    emittedValue.current = String(value);
    setCustomText(String(value));
  }, [value]);
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !anchor.current?.contains(target) &&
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
      if (!options[next].disabled && !options[next].hidden) {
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
          !option.disabled && !option.hidden && option.label.toLocaleLowerCase().startsWith(query)
      );
      if (match >= 0) {
        if (!open) setOpen(true);
        setActive(match);
      }
    }
  };
  return (
    <>
      <div ref={anchor} className={`select-control${editing ? " select-control-custom" : ""}${fitContent ? " select-control-fit" : ""}`}>
      {editing && <>
        {custom?.prefix && <span className="select-affix">{custom.prefix}</span>}
        <input ref={input} id={id} type="number" inputMode="numeric" required
          aria-label={label} aria-describedby={describedBy} className="select-custom-input"
          min={custom?.min ?? 0} max={custom?.max} step={custom?.step ?? 1} placeholder={custom?.placeholder || "Value"}
          value={customText} disabled={disabled}
          onChange={event => {
            setCustomText(event.target.value);
            if (event.target.validity.valid) { emittedValue.current = event.target.value; onChange({target: {value: event.target.value}}); }
          }}
          onKeyDown={event => {
            if (event.key === "Enter") { event.preventDefault(); event.currentTarget.reportValidity(); }
            if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setCustomMode(false); setCustomText(String(value)); setOpen(false); }
          }}/>
        {custom?.suffix && <span className="select-affix">{custom.suffix}</span>}
      </>}
      <button
        ref={trigger}
        type="button"
        id={editing ? undefined : id}
        role="combobox"
        className={`select-trigger ${className} ${optionClassNames?.[String(value)] || ""}`}
        disabled={disabled}
        aria-label={editing ? `${label || "Value"} options` : label}
        aria-describedby={describedBy}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open ? `${listId}-${active}` : undefined}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={keyDown}
        onBlur={() => setOpen(false)}
      >
        {!editing && optionIcons?.[String(value)] && <Icon name={optionIcons[String(value)]}/>}
        {!editing && <span>{options[selected]?.label || "Choose an option"}</span>}
        <Icon name="chevronDown" />
      </button>
      </div>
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
            className={`select-menu surface-popover ${
              fitContent ? "select-menu-fit-content" : ""
            } ${menuClassName}`}
            data-side={position?.side}
            style={{
              top: position?.top ?? 0,
              left: position?.left ?? 0,
              width: fitContent ? "max-content" : position?.width,
              minWidth: position?.minWidth,
              maxWidth: fitContent ? "var(--select-menu-max-width, calc(100vw - 24px))" : undefined,
              maxHeight: Math.min(position?.maxHeight ?? 320, 320),
              visibility: position?.visible ? "visible" : "hidden",
            }}
          >
            {options.map((option, index) => option.hidden ? null : (
              <div
                key={`${option.value}-${index}`}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={index === selected}
                aria-disabled={option.disabled || undefined}
                className={`select-option ${optionClassNames?.[option.value] || ""} ${active === index ? "active" : ""} ${
                  index === selected ? "selected" : ""
                }`}
                onPointerMove={() => {
                  if (!option.disabled) setActive(index);
                }}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => choose(index)}
              >
                {optionIcons?.[option.value] && <Icon name={optionIcons[option.value]}/>}
                <span>
                  {option.label}
                  {option.description && (
                    <small className="select-option-description">
                      {option.description}
                    </small>
                  )}
                </span>
                {index === selected && <Icon name="check" />}
              </div>
            ))}
          </div>,
          document.body
        )}
    </>
  );
}
