import { useEffect, useId, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import "./disclosure.css";

/** A keyboard-accessible disclosure whose content remains mounted while closed. */
export function Disclosure({
  summary,
  children,
  className = "",
  defaultOpen = false,
  open,
  onOpenChange,
  shimmer = false,
}: {
  summary: ReactNode;
  children: ReactNode;
  className?: string;
  defaultOpen?: boolean;
  // Like the native details `open` attribute, changes also update local state.
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  shimmer?: boolean;
}) {
  const [expanded, setExpanded] = useState(open ?? defaultOpen);
  const id = useId();
  const triggerId = `${id}-trigger`;
  const contentId = `${id}-content`;

  useEffect(() => {
    if (open !== undefined) setExpanded(open);
  }, [open]);

  return (
    <div
      className={`disclosure ${className}`.trim()}
      data-expanded={expanded ? "true" : "false"}
    >
      <button
        type="button"
        id={triggerId}
        className="disclosure-trigger"
        aria-expanded={expanded}
        aria-controls={contentId}
        onClick={() => {
          const next = !expanded;
          setExpanded(next);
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
      </button>
      <div
        id={contentId}
        className="disclosure-region"
        role="region"
        aria-labelledby={triggerId}
        aria-hidden={!expanded}
        inert={!expanded}
      >
        <div className="disclosure-clip">
          <div className="disclosure-content">{children}</div>
        </div>
      </div>
    </div>
  );
}
