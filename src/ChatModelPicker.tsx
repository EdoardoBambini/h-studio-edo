import { Tooltip } from "./Tooltip";
import { supportedReasoningEffort } from "./lib/modelReasoning";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { useOverlayPosition } from "./overlays";
import { scrollbarControlsTarget } from "./CapturedScrollbars";

export interface ChatModelOption {
  alias: string;
  source?: "internal" | "external";
  label: string;
  efforts: string[];
  defaultEffort?: string | null;
  editDisabledReason?: string;
}

export function ChatModelMenuRow({
  option,
  selected,
  onChoose,
  onEdit,
}: {
  option: ChatModelOption;
  selected: boolean;
  onChoose: (option: ChatModelOption) => void;
  onEdit?: (alias: string) => void;
}) {
  const editButton = onEdit ? <button type="button" className="chat-model-edit" role="menuitem"
    aria-label={`Edit ${option.label}`} aria-haspopup="dialog" disabled={!!option.editDisabledReason}
    onClick={() => onEdit(option.alias)}><Icon name="settings" /></button> : null;
  return (
    <div className="chat-model-row" role="presentation">
      <button
        type="button"
        className="chat-model-select"
        role={option.efforts.length ? "menuitem" : "menuitemradio"}
        aria-checked={option.efforts.length ? undefined : selected}
        aria-haspopup={option.efforts.length ? "menu" : undefined}
        data-model-alias={option.alias}
        data-selected={selected}
        onClick={() => onChoose(option)}
      >
        <span>{option.label}</span>
        {selected && <Icon name="check" />}
      </button>
      {option.editDisabledReason && editButton
        ? <Tooltip content={option.editDisabledReason}>{editButton}</Tooltip> : editButton}
    </div>
  );
}

export function ChatModelPicker({
  options,
  value,
  effort,
  disabled,
  onSelect,
  onAddModel,
  onEditModel,
  onDownloadModel,
  internalLabel = "Internal",
}: {
  options: ChatModelOption[];
  value: string;
  effort: string | null;
  disabled: boolean;
  onSelect: (alias: string, effort: string | null) => void;
  onAddModel?: () => void;
  onEditModel?: (alias: string) => void;
  onDownloadModel?: () => void;
  internalLabel?: string;
}) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [reasoningAlias, setReasoningAlias] = useState<string | null>(null);
  const previousModel = useRef<string | null>(null);
  const selected = options.find((option) => option.alias === value);
  const selectedEffort =
    supportedReasoningEffort(selected?.efforts, effort) ||
    supportedReasoningEffort(selected?.efforts, selected?.defaultEffort);
  const reasoningModel = options.find(
    (option) => option.alias === reasoningAlias && option.efforts.length > 0
  );
  const position = useOverlayPosition(
    trigger,
    menu,
    open,
    "top",
    "start",
    false,
    reasoningModel?.alias || "models",
    true
  );
  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  const choose = (alias: string, nextEffort: string | null) => {
    close();
    onSelect(
      alias,
      supportedReasoningEffort(
        options.find((option) => option.alias === alias)?.efforts,
        nextEffort
      )
    );
  };
  const showModel = (option: ChatModelOption) => {
    if (!option.efforts.length) {
      choose(option.alias, null);
      return;
    }
    previousModel.current = option.alias;
    setReasoningAlias(option.alias);
  };
  const showModels = () => setReasoningAlias(null);
  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !trigger.current?.contains(target) &&
        !menu.current?.contains(target) &&
        !scrollbarControlsTarget(event.target, menu.current)
      )
        setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
    };
  }, [open]);
  useLayoutEffect(() => {
    if (!open) return;
    const focusMenu = () => {
      if (menu.current) menu.current.scrollTop = 0;
      const buttons = Array.from(
        menu.current?.querySelectorAll<HTMLButtonElement>(
          '[role="menuitem"],[role="menuitemradio"]'
        ) || []
      );
      const previous = reasoningModel
        ? undefined
        : buttons.find(
            (button) => button.dataset.modelAlias === previousModel.current
          );
      (
        previous ||
        buttons.find(
          (button) => button.getAttribute("aria-checked") === "true"
        ) ||
        buttons.find((button) => button.dataset.selected === "true") ||
        buttons[0]
      )?.focus();
    };
    focusMenu();
    const frame = requestAnimationFrame(() => {
      if (!menu.current?.contains(document.activeElement)) focusMenu();
    });
    return () => cancelAnimationFrame(frame);
  }, [open, reasoningModel?.alias]);
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (reasoningModel) showModels();
      else close();
    }
    if (event.key === "ArrowLeft" && reasoningModel) {
      event.preventDefault();
      showModels();
    }
    if (event.key === "ArrowRight" && !reasoningModel) {
      const alias = (document.activeElement as HTMLButtonElement)?.dataset
        .modelAlias;
      const option = options.find((item) => item.alias === alias);
      if (option?.efforts.length) {
        event.preventDefault();
        showModel(option);
      }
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
          setReasoningAlias(null);
          previousModel.current = null;
          setOpen((value) => !value);
        }}
        onKeyDown={(event) => {
          if (
            !open &&
            ["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)
          ) {
            event.preventDefault();
            setReasoningAlias(null);
            previousModel.current = null;
            setOpen(true);
          }
        }}
      >
        <Icon name="robot"/>
        <span>{selected?.label || value || "Select model"}</span>
        {selectedEffort && <small>{selectedEffort}</small>}
        <Icon name="chevronDown" />
      </button>
      {open &&
        createPortal(
          <div
            ref={menu}
            id={id}
            className="chat-model-menu"
            role="menu"
            aria-label={
              reasoningModel
                ? `Reasoning for ${reasoningModel.label}`
                : "Models"
            }
            onKeyDown={keys}
            data-side={position?.side}
            style={{
              top: position?.top ?? 0,
              left: position?.left ?? 0,
              maxHeight: position?.maxHeight,
              minWidth: position?.minWidth,
              visibility: position?.visible ? "visible" : "hidden",
            }}
          >
            <div
              key={reasoningModel?.alias || "models"}
              className="chat-model-menu-content"
            >
              {reasoningModel ? (
                <>
                  <div className="chat-model-submenu-heading">
                    <button
                      type="button"
                      aria-label="Back to models"
                      onClick={showModels}
                    >
                      <Icon name="chevron" />
                      <span>{reasoningModel.label}</span>
                    </button>
                  </div>
                  {[null, ...reasoningModel.efforts].map((level) => (
                    <button
                      type="button"
                      key={level || "default"}
                      role="menuitemradio"
                      aria-checked={
                        reasoningModel.alias === value && effort === level
                      }
                      onClick={() => choose(reasoningModel.alias, level)}
                    >
                      <span>
                        {level || "Model default"}
                        {!level && reasoningModel.defaultEffort && (
                          <small>{reasoningModel.defaultEffort}</small>
                        )}
                      </span>
                      {reasoningModel.alias === value && effort === level && (
                        <Icon name="check" />
                      )}
                    </button>
                  ))}
                </>
              ) : (
                <>
                  {(["internal", "external"] as const).map((source) => (
                    <div
                      className="chat-model-group"
                      role="group"
                      aria-label={source === "internal" ? internalLabel : "External"}
                      key={source}
                    >
                      <div
                        className="chat-model-group-label"
                        role="presentation"
                      >
                        <span>{source === "internal" ? internalLabel : "External"}</span>
                        <i />
                      </div>
                      {options
                        .filter(
                          (option) => (option.source || "internal") === source
                        )
                        .map((option) => (
                          <ChatModelMenuRow
                            key={option.alias}
                            option={option}
                            selected={option.alias === value}
                            onChoose={showModel}
                            onEdit={onEditModel ? (alias) => { close(); onEditModel(alias); } : undefined}
                          />
                        ))}
                      {source === "internal" && onDownloadModel && (
                        <button type="button" role="menuitem" className="chat-model-add"
                          onClick={() => { close(); onDownloadModel(); }}>
                          <Icon name="download" /><span>Download model</span>
                        </button>
                      )}
                      {source === "external" && onAddModel && (
                        <button
                          type="button"
                          role="menuitem"
                          className="chat-model-add"
                          onClick={() => {
                            close();
                            onAddModel();
                          }}
                        >
                          <Icon name="plus" />
                          <span>Add model</span>
                        </button>
                      )}
                    </div>
                  ))}
                </>
              )}
            </div>
          </div>,
          document.body
        )}
    </>
  );
}
