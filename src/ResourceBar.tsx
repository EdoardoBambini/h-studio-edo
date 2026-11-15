import { Tooltip } from "./Tooltip";
import { resourceSegments } from "./lib/resourceUsage";
import "./resource-bar.css";

const percent = (value: number) => `${Number(value.toFixed(1))}%`;

export function ResourceBar({ label, value, appValue, compact = false, attribution }: {
  label: string;
  value: number | null | undefined;
  appValue?: number | null;
  compact?: boolean;
  attribution?: string;
}) {
  const segments = resourceSegments(value, appValue);
  const hasDivider = (segments.system ?? 0) > 0 && (segments.app ?? 0) > 0;
  const description = segments.used == null ? "Usage unavailable" : segments.app == null
    ? `${percent(segments.used)} used`
    : `${percent(segments.used)} used; System ${percent(segments.system!)}; hStudio ${percent(segments.app)}`;
  return <div className={`resource-usage${compact ? " compact" : ""}`}>
    <div className={`resource-usage-track${hasDivider ? " has-segment-divider" : ""}`} role="progressbar" aria-label={label}
      aria-valuemin={0} aria-valuemax={100} aria-valuenow={segments.used ?? undefined}
      aria-valuetext={description}>
      <span className="resource-usage-system" style={{ width: `${segments.system ?? 0}%` }} />
      {segments.app != null && <span className="resource-usage-app" style={{ width: `${segments.app}%` }} />}
    </div>
    {segments.used != null && <div className="resource-usage-legend">
      <Tooltip content={segments.app == null ? `${description}. Per-process attribution is unavailable.` : `${percent(segments.system!)} — usage not attributed to hStudio.`}>
        <span className="resource-usage-key"><i className="resource-usage-system" />{segments.app == null ? "Total" : "System"}</span>
      </Tooltip>
      {segments.app != null && <Tooltip content={`${percent(segments.app)} — ${attribution || "Provider and its child processes; includes the desktop app when it owns the provider."}`}>
        <span className="resource-usage-key"><i className="resource-usage-app" />hStudio</span>
      </Tooltip>}
    </div>}
  </div>;
}
