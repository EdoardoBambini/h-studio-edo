import { createContext, useContext, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import "./disclosure.css";

export interface DisclosureState {
  expanded: boolean;
  opened: boolean;
  inputOpen?: boolean;
}
export type DisclosureStateCache = Map<string, DisclosureState>;
/** The caller owns the lifetime and scope; unrelated disclosures never persist. */
export const DisclosureStateContext = createContext<DisclosureStateCache | null>(null);

/** A keyboard-accessible disclosure whose content remains mounted while closed. */
export function Disclosure({
  summary,
  children,
  className = "",
  defaultOpen = false,
  open,
  onOpenChange,
  shimmer = false,
  lazy = false,
  stateKey,
  headerActions,
}: {
  summary: ReactNode;
  children: ReactNode;
  className?: string;
  defaultOpen?: boolean;
  // Like the native details `open` attribute, changes also update local state.
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  shimmer?: boolean;
  lazy?: boolean;
  /** Stable identity inside a caller-provided DisclosureStateContext. */
  stateKey?: string;
  /** Sibling controls remain independent of the disclosure's trigger button. */
  headerActions?: ReactNode;
}) {
  const cache = useContext(DisclosureStateContext);
  const initial = useRef(stateKey ? cache?.get(stateKey) : undefined);
  const initiallyExpanded = initial.current && (open === undefined || open === initial.current.inputOpen)
    ? initial.current.expanded : open ?? defaultOpen;
  const [expanded, setExpanded] = useState(initiallyExpanded);
  const [opened, setOpened] = useState(!!initial.current?.opened || initiallyExpanded);
  const previousInputOpen = useRef(open);
  const id = useId();
  const triggerId = `${id}-trigger`;
  const contentId = `${id}-content`;

  useEffect(() => {
    // A changed controlled value still wins (for example working → done).
    // An unchanged value must not undo a user's expansion after a remount.
    const nextExpanded = open !== previousInputOpen.current && open !== undefined ? open : expanded;
    const nextOpened = opened || open === true;
    previousInputOpen.current = open;
    if (nextExpanded !== expanded) setExpanded(nextExpanded);
    if (nextOpened !== opened) setOpened(nextOpened);
    if (stateKey) cache?.set(stateKey, {expanded: nextExpanded, opened: nextOpened, inputOpen: open});
  }, [open, expanded, opened, cache, stateKey]);

  const trigger = <button
        type="button"
        id={triggerId}
        className="disclosure-trigger"
        aria-expanded={expanded}
        aria-controls={contentId}
        onClick={() => {
          const next = !expanded;
          setExpanded(next);
          if (next) setOpened(true);
          // Save before notifying the parent, which may immediately unmount it.
          if (stateKey) cache?.set(stateKey, {expanded: next, opened: opened || next, inputOpen: open});
          onOpenChange?.(next);
        }}
      >
        {shimmer ? <span className="disclosure-shine">
          <span className="disclosure-label">{summary}</span>
          <Icon name="chevron" className="disclosure-chevron" />
        </span> : <>
          <span className="disclosure-label">{summary}</span>
          <Icon name="chevron" className="disclosure-chevron" />
        </>}
      </button>;
  return (
    <div
      className={`disclosure ${className}`.trim()}
      data-expanded={expanded ? "true" : "false"}
    >
      {headerActions ? <div className="disclosure-heading">
        {trigger}<div className="disclosure-header-actions">{headerActions}</div>
      </div> : trigger}
      <div
        id={contentId}
        className="disclosure-region"
        role="region"
        aria-labelledby={triggerId}
        aria-hidden={!expanded}
        inert={!expanded}
      >
        <div className="disclosure-clip">
          <div className="disclosure-content">{(!lazy || opened || expanded) && children}</div>
        </div>
      </div>
    </div>
  );
}
