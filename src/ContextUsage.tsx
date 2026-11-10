import { contextOccupancy, type AgentUsage } from "./lib/agent";
import { AUTO_CONTEXT_STATUS } from "./lib/modelContext";
import { Tooltip } from "./ui";

export function ContextUsage({
  context,
  autoContext,
  usage,
  estimatedTokens,
}: {
  context: number | null;
  autoContext?: boolean;
  usage: AgentUsage;
  estimatedTokens?: number | null;
}) {
  const { tokens, fraction, estimated } = contextOccupancy(context, usage, estimatedTokens);
  const count = (value: number) => value.toLocaleString();
  const usedFraction = Math.min(1, Math.max(0, fraction ?? 0));
  const details = [
    ...(context === null ? [
      autoContext ? AUTO_CONTEXT_STATUS : "Context limit not reported",
      ...(tokens === null ? [] : [`${count(tokens)} tokens`]),
    ] : [
      fraction === null ? "No usage recorded yet" : `Context used ${estimated ? "~" : ""}${Math.round(fraction * 100)}%`,
      tokens === null ? `Capacity: ${count(context)} tokens` : `${count(tokens)} / ${count(context)} tokens`,
    ]),
    ...(estimated ? ["Estimated"] : []),
    ...(context === null ? [] : ["Compacts automatically"]),
  ].join("\n");
  return (
    <Tooltip content={details} focusable>
      <span
        className="context-usage"
        role="progressbar"
        aria-label="Context usage"
        aria-valuemin={0}
        aria-valuemax={context || undefined}
        aria-valuenow={
          tokens === null || context === null
            ? undefined
            : Math.min(context, tokens)
        }
        aria-valuetext={details}
      >
        <svg width="24" height="24" viewBox="0 0 24 24" aria-hidden="true">
          <circle className="context-usage-track" cx="12" cy="12" r="9" />
          <circle
            className="context-usage-fill"
            cx="12"
            cy="12"
            r="9"
            pathLength="100"
            strokeDasharray="100 100"
            strokeDashoffset={100 * (1 - usedFraction)}
            strokeOpacity={fraction === null || usedFraction === 0 ? 0 : 1}
            transform="rotate(-90 12 12)"
          />
        </svg>
      </span>
    </Tooltip>
  );
}
