import { Spinner } from "./Spinner";
import { ResourceBar } from "./ResourceBar";
import { isValidElement, useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./icons";
import { Tooltip } from "./Tooltip";
export { Tooltip } from "./Tooltip";
export { Select } from "./Select";
export function Button({
  children,
  icon,
  onClick,
  disabled = false,
  busy = false,
  variant = "",
  small = false,
  title,
  type = "button",
  disabledReason,
  ariaLabel,
  validate = false,
}: {
  children?: ReactNode;
  icon?: IconName;
  onClick?: () => void;
  disabled?: boolean;
  busy?: boolean;
  variant?: string;
  small?: boolean;
  title?: string;
  type?: "button" | "submit";
  disabledReason?: string;
  ariaLabel?: string;
  validate?: boolean;
}) {
  const inactive = disabled || busy;
  const reason = disabledReason || (busy ? "Operation in progress." : title);
  const button = (
    <button
      type={type}
      className={`button ${(icon || busy) && children == null ? "icon-only icon-control" : ""} ${icon === "copy" ? "copy-control" : ""} ${variant} ${small ? "small" : ""}`}
      onClick={(event) => {
        if (validate) {
          const scope = event.currentTarget.closest('[role="dialog"]') || event.currentTarget.closest("main");
          const invalid = scope?.querySelector<HTMLInputElement>("input:invalid,textarea:invalid");
          if (invalid) { invalid.focus({preventScroll: true}); invalid.reportValidity(); return; }
        }
        onClick?.();
      }}
      disabled={inactive}
      aria-label={ariaLabel ?? (children == null ? title : undefined)}
      aria-busy={busy || undefined}
    >
      {busy ? <Spinner /> : icon ? <Icon name={icon} /> : null}
      {children}
    </button>
  );
  return inactive && reason ? (
    <ControlHint reason={reason}>{button}</ControlHint>
  ) : title ? (
    <Tooltip content={title}>{button}</Tooltip>
  ) : (
    button
  );
}
export function Badge({
  children,
  tone = "",
}: {
  children: ReactNode;
  tone?: string;
}) {
  return <span className={`badge ${tone}`}>{children}</span>;
}
export function Panel({
  title,
  icon,
  action,
  children,
  className = "",
  subtitle,
}: {
  title?: string;
  icon?: IconName;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
  subtitle?: string;
}) {
  return (
    <section className={`panel surface-card ${className}`}>
      {title && (
        <div className="panel-header">
          <div>
            <h2>
              {icon && <Icon name={icon} />} {title}
            </h2>
            {subtitle && <small>{subtitle}</small>}
          </div>
          {action}
        </div>
      )}
      {children}
    </section>
  );
}
export function Empty({
  icon = "layers",
  title,
  children,
  action,
}: {
  icon?: IconName;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="empty-state">
      <div className="empty-icon">
        <Icon name={icon} />
      </div>
      <h3>{title}</h3>
      {children && <p>{children}</p>}
      {action}
    </div>
  );
}
export function Notice({
  children,
  tone = "",
  icon = "info",
}: {
  children: ReactNode;
  tone?: string;
  icon?: IconName;
}) {
  return (
    <div className={`notice surface-inset ${tone}`}>
      <Icon name={icon} />
      <div>{children}</div>
    </div>
  );
}
export function PageHeading({
  title,
  description,
  children,
  className = "",
  actionsClassName = "",
}: {
  title: string;
  description: string;
  children?: ReactNode;
  className?: string;
  actionsClassName?: string;
}) {
  return (
    <header className={`page-heading ${className}`}>
      <div className="page-heading-copy">
        <h1>{title}</h1>
        <p>{description}</p>
      </div>
      {children && <div className={`heading-actions ${actionsClassName}`}>{children}</div>}
    </header>
  );
}
export function Switch({
  checked,
  onChange,
  label,
  disabled = false,
  disabledReason,
  indeterminate,
}: {
  checked: boolean;
  onChange: () => void;
  label: string;
  disabled?: boolean;
  disabledReason?: string;
  /** Supplying this opts into aggregate checkbox semantics, including false. */
  indeterminate?: boolean;
}) {
  const control = (
    <button
      type="button"
      className={`switch ${indeterminate ? "mixed" : checked ? "on" : ""}`}
      role={indeterminate === undefined ? "switch" : "checkbox"}
      aria-checked={indeterminate ? "mixed" : checked}
      aria-label={label}
      onClick={onChange}
      disabled={disabled}
    >
      <i />
    </button>
  );
  // Busy/disabled hints must not replace the button's DOM: the same thumb
  // needs to survive the response that applies the new checked state.
  return <Tooltip content={disabled ? disabledReason || "" : ""} keepMounted focusable className="control-hint switch-control">
    {control}
  </Tooltip>;
}
export function StatCard({
  label,
  value,
  unit,
  icon,
  foot,
  progress,
  appProgress,
  appAttribution,
}: {
  label: string;
  value: ReactNode;
  unit?: string;
  icon: IconName;
  foot: string;
  progress?: number | null;
  appProgress?: number | null;
  appAttribution?: string;
}) {
  return (
    <section className="stat-card surface-card">
      <div className="stat-top">
        <span>{label}</span>
        <div className="stat-icon">
          <Icon name={icon} />
        </div>
      </div>
      <div className="stat-value">
        {value}
        <span>{unit}</span>
      </div>
      <div className={`stat-foot${progress != null ? " with-progress" : ""}`}>
        <span className="stat-description">{foot}</span>
        {progress !== undefined && progress !== null && (
          <ResourceBar label={label} value={progress} appValue={appProgress} attribution={appAttribution} compact />
        )}
      </div>
    </section>
  );
}
export function Modal({
  title,
  description,
  children,
  footer,
  headerDetails,
  headerActions,
  onBack,
  backLabel = "Back",
  backDisabled = false,
  className = "",
  onClose,
}: {
  title: string;
  description?: string;
  children?: ReactNode;
  footer?: ReactNode;
  headerDetails?: ReactNode;
  headerActions?: ReactNode;
  onBack?: () => void;
  backLabel?: string;
  backDisabled?: boolean;
  className?: string;
  onClose: () => void;
}) {
  const panel = useRef<HTMLElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    // An originating popover may disappear while its dialog is open. Such
    // surfaces can name a stable control to receive focus when that happens.
    const origin = previous?.closest<HTMLElement>("[data-focus-return-to]")
      || (previous === document.body ? document.querySelector<HTMLElement>('.rail-sidebar-preview[data-focus-return-to]:not([aria-hidden="true"])') : null);
    const returnId = origin?.dataset.focusReturnTo;
    const fallback = returnId ? document.getElementById(returnId) : null;
    const oldOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    const focusables = () =>
      Array.from(
        panel.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],[tabindex="0"]',
        ) || [],
      );
    (panel.current?.querySelector<HTMLButtonElement>('[aria-label="Close dialog"]') || focusables()[0])?.focus();
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusables();
      const first = items[0],
        last = items[items.length - 1];
      if (!first) {
        event.preventDefault();
        panel.current?.focus();
      } else if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("keydown", key);
      document.body.style.overflow = oldOverflow;
      const target = previous?.isConnected && previous !== document.body && !previous.closest("[inert]") ? previous : fallback;
      if (target?.isConnected) {
        target.setAttribute("data-restoring-focus", "");
        try {target.focus({preventScroll:true});}
        finally {target.removeAttribute("data-restoring-focus");}
      }
    };
  }, []);
  const dialog = (
    <div
      className="modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <section
        ref={panel}
        tabIndex={-1}
        className={`modal surface-popover ${className}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className={`modal-header${onBack ? " has-back" : ""}`}>
          <div className="modal-titlebar">
            <div className="modal-heading-with-back">
              {onBack && <Button small icon="arrowLeft" title={backLabel} ariaLabel={backLabel} disabled={backDisabled} disabledReason={backDisabled ? "Wait for the update to finish." : undefined} onClick={onBack}/>}
              <h2>{title}</h2>
            </div>
            <div className="modal-header-actions">{headerActions}<button
              className="icon-button icon-control"
              onClick={onClose}
              aria-label="Close dialog"
            >
              <Icon name="close" />
            </button></div>
          </div>
          {(description || headerDetails) && <div className="modal-heading-details">
            {description && <p>{description}</p>}
            {headerDetails}
          </div>}
        </div>
        {children !== undefined && children !== null && <div className="modal-body">{children}</div>}
        {footer && <div className="modal-footer">{footer}</div>}
      </section>
    </div>
  );
  // Desktop dialogs and floating navigation share the app's stacking context.
  // A page's entry animation must not trap its backdrop beneath a popover.
  const host = typeof document === "undefined" ? null : document.querySelector(".app");
  return host ? createPortal(dialog,host) : dialog;
}
export function transferRate(value: number) {
  if (!Number.isFinite(value) || value <= 0) return "0 B/s";
  const units = ["B/s", "KB/s", "MB/s", "GB/s", "TB/s"];
  const unit = Math.min(Math.floor(Math.log10(value) / 3), units.length - 1);
  const index = Math.max(0, unit);
  return `${(value / 1000 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

export function bytes(value: number | null | undefined, precision = 1) {
  if (value === null || value === undefined || !Number.isFinite(value))
    return "—";
  if (value === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  if (value < 1e6)
    return value < 1e3 ? `${value} B` : `${(value / 1e3).toFixed(0)} KB`;
  const p = value >= 1e12 ? 4 : value >= 1e9 ? 3 : 2;
  return `${(value / 1000 ** p).toFixed(precision)} ${units[p]}`;
}
export function number(value: number | null | undefined, digits = 0) {
  return value === null || value === undefined || !Number.isFinite(value)
    ? "—"
    : new Intl.NumberFormat("en-US", { maximumFractionDigits: digits }).format(
        value,
      );
}
export function percentage(value: number | null | undefined) {
  return value === null || value === undefined ? "—" : `${number(value, 1)}%`;
}
export function duration(seconds: number | null | undefined) {
  if (seconds === null || seconds === undefined) return "—";
  if (seconds < 60) return `${Math.floor(seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
}
export function relativeTime(timestamp: string | number | null | undefined) {
  if (!timestamp) return "";
  const ms =
    typeof timestamp === "number" ? timestamp : new Date(timestamp).getTime();
  const seconds = (Date.now() - ms) / 1e3;
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ago`;
  return new Date(ms).toLocaleDateString();
}

export function ControlHint({
  reason,
  children,
}: {
  reason: string;
  children: ReactNode;
  /** Lets Field associate its label with a control nested inside this hint. */
  id?: string;
}) {
  if (!reason.trim()) return <>{children}</>;
  return (
    <Tooltip content={reason} focusable className="control-hint">
      {children}
    </Tooltip>
  );
}
export function LockedSection({
  locked,
  title,
  reason,
  action,
  children,
  className = "",
}: {
  locked: boolean;
  title: string;
  reason: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={`locked-section ${locked ? "is-locked" : ""} ${className}`}>
      <div
        className="locked-content"
        inert={locked || undefined}
        aria-hidden={locked || undefined}
      >
        {children}
      </div>
      {locked && (
        <div className="section-lock" role="note">
          <div className="section-lock-copy surface-popover">
            <Icon name="shield" />
            <h3>{title}</h3>
            <p>{reason}</p>
            {action}
          </div>
        </div>
      )}
    </div>
  );
}
export function Field({
  label,
  help,
  htmlFor,
  children,
}: {
  label: string;
  help?: string;
  htmlFor?: string;
  children: ReactNode;
}) {
  const id = htmlFor || (isValidElement<{id?: string}>(children) ? children.props.id : undefined) || label.toLowerCase().replaceAll(" ", "-");
  return (
    <div className="form-field">
      <label htmlFor={id}>{label}</label>
      {children}
      {help && <p className="form-help">{help}</p>}
    </div>
  );
}
export function Setting({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <div className="setting-row">
      <div className="setting-copy">
        <h3>{title}</h3>
        <p>{description}</p>
      </div>
      {children}
    </div>
  );
}
