import { Tooltip } from "./Tooltip";
import { AUTO_CONTEXT_STATUS } from "./lib/modelContext";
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
  provider?: string;
  contextSize?: number | null;
  autoContext?: boolean;
  imageModel?: boolean;
  capabilities?: readonly string[];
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

function ModelInfo({option, internalLabel}: {option: ChatModelOption; internalLabel: string}) {
  const context = option.contextSize && option.contextSize > 0 && Number.isFinite(option.contextSize)
    ? `${new Intl.NumberFormat(undefined, {notation: "compact", maximumFractionDigits: 1}).format(option.contextSize)} context`
    : option.autoContext ? AUTO_CONTEXT_STATUS : "Context limit not reported";
  return <div className="chat-model-info" role="presentation">
    <span>{option.provider || (option.source === "external" ? "Remote provider" : internalLabel)}</span>
    {!option.imageModel && <span>{context}</span>}
    {!!option.capabilities?.length && <span>{option.capabilities.join(", ")}</span>}
  </div>;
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
  internalLabel = "This device",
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
  const [view, setView] = useState<"models" | "quick" | null>(null);
  const [reasoningAlias, setReasoningAlias] = useState<string | null>(null);
  const previousModel = useRef<string | null>(null);
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const focusQuick = useRef(false);
  const open = view !== null;
  const selected = options.find((option) => option.alias === value);
  const selectedEffort =
    supportedReasoningEffort(selected?.efforts, effort) ||
    supportedReasoningEffort(selected?.efforts, selected?.defaultEffort);
  const reasoningModel = view === "quick" ? selected : options.find(
    (option) => option.alias === reasoningAlias && option.efforts.length > 0
  );
  const checkedEffort = supportedReasoningEffort(reasoningModel?.efforts, effort);
  const position = useOverlayPosition(
    trigger,
    menu,
    open,
    "top",
    "start",
    false,
    `${view}:${reasoningModel?.alias || "models"}`,
    true
  );
  const close = () => {
    clearTimeout(hoverTimer.current);
    setView(null);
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
  const toggleModels = () => {
    clearTimeout(hoverTimer.current);
    setReasoningAlias(null);
    previousModel.current = null;
    setView(current => current === "models" ? null : "models");
  };
  const hideQuick = () => {
    clearTimeout(hoverTimer.current);
    hoverTimer.current = setTimeout(() => {
      if (!menu.current?.contains(document.activeElement)) {
        setView(current => current === "quick" ? null : current);
      }
    }, 180);
  };
  useEffect(() => () => clearTimeout(hoverTimer.current), []);
  useEffect(() => {
    if (disabled || !selected) {
      clearTimeout(hoverTimer.current);
      setView(current => disabled || current === "quick" ? null : current);
    }
  }, [disabled, selected?.alias]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !trigger.current?.contains(target) &&
        !menu.current?.contains(target) &&
        !scrollbarControlsTarget(event.target, menu.current)
      )
        setView(null);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
    };
  }, [open]);
  useEffect(() => {
    if (view !== "quick") return;
    const dismiss = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") setView(null);
    };
    document.addEventListener("keydown", dismiss);
    return () => document.removeEventListener("keydown", dismiss);
  }, [view]);
  useLayoutEffect(() => {
    if (!view || (view === "quick" && !focusQuick.current)) return;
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
  }, [view, reasoningModel?.alias]);
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (reasoningModel && view === "models") showModels();
      else close();
    }
    if (event.key === "ArrowLeft" && reasoningModel && view === "models") {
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
      close();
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
        aria-keyshortcuts={selected ? "ArrowRight" : undefined}
        data-model-menu-open={view === "models"}
        disabled={disabled}
        onPointerEnter={(event) => {
          if (event.pointerType !== "mouse" || !selected || view === "models") return;
          clearTimeout(hoverTimer.current);
          if (view === "quick") return;
          hoverTimer.current = setTimeout(() => {
            focusQuick.current = false;
            setView(current => current ?? "quick");
          }, 250);
        }}
        onPointerLeave={(event) => { if (event.pointerType === "mouse") hideQuick(); }}
        onClick={toggleModels}
        onKeyDown={(event) => {
          if (event.key === "Escape" && view === "quick") {
            event.preventDefault();
            event.stopPropagation();
            close();
          } else if (event.key === "ArrowRight" && view !== "models" && selected) {
            event.preventDefault();
            clearTimeout(hoverTimer.current);
            focusQuick.current = true;
            if (view === "quick") menu.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
            else setView("quick");
          } else if (view !== "models" && ["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)) {
            event.preventDefault();
            toggleModels();
          }
        }}
      >
        <Icon name={selected?.imageModel ? "image" : "robot"}/>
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
            role={view === "quick" && !reasoningModel?.efforts.length ? "group" : "menu"}
            aria-label={
              reasoningModel
                ? `${reasoningModel.efforts.length ? "Reasoning" : "Model information"} for ${reasoningModel.label}`
                : "Models"
            }
            onKeyDown={keys}
            onPointerEnter={() => clearTimeout(hoverTimer.current)}
            onPointerLeave={(event) => { if (view === "quick" && event.pointerType === "mouse") hideQuick(); }}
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
              key={`${view}:${reasoningModel?.alias || "models"}`}
              className="chat-model-menu-content"
            >
              {reasoningModel ? (
                <>
                  {view === "models" && <div className="chat-model-submenu-heading">
                    <button
                      type="button"
                      aria-label="Back to models"
                      onClick={showModels}
                    >
                      <Icon name="chevron" />
                      <span>{reasoningModel.label}</span>
                    </button>
                  </div>}
                  {(reasoningModel.efforts.length ? [null, ...reasoningModel.efforts] : []).map((level) => (
                    <button
                      type="button"
                      key={level || "default"}
                      role="menuitemradio"
                      aria-checked={
                        reasoningModel.alias === value && checkedEffort === level
                      }
                      onClick={() => choose(reasoningModel.alias, level)}
                    >
                      <span>
                        {level || "Model default"}
                        {!level && reasoningModel.defaultEffort && (
                          <small>{reasoningModel.defaultEffort}</small>
                        )}
                      </span>
                      {reasoningModel.alias === value && checkedEffort === level && (
                        <Icon name="check" />
                      )}
                    </button>
                  ))}
                  <ModelInfo option={reasoningModel} internalLabel={internalLabel} />
                </>
              ) : (
                <>
                  {(["internal", "external"] as const).map((source) => (
                    <div
                      className="chat-model-group"
                      role="group"
                      aria-label={source === "internal" ? internalLabel : "remote"}
                      key={source}
                    >
                      <div
                        className="chat-model-group-label"
                        role="presentation"
                      >
                        <span>{source === "internal" ? internalLabel : "remote"}</span>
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
                            onEdit={onEditModel && !option.imageModel ? (alias) => { close(); onEditModel(alias); } : undefined}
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
