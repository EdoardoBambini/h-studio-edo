import {
  contextOccupancy,
  type AgentEstimate,
  type AgentUsage,
} from "./lib/agent";
import { Tooltip } from "./ui";

export function ContextUsage({
  context,
  estimate,
  usage,
  draft,
}: {
  context: number | null;
  estimate: AgentEstimate | null;
  usage: AgentUsage;
  draft: string;
}) {
  const { tokens, fraction } = contextOccupancy(context, estimate, draft);
  const count = (value: number) => value.toLocaleString();
  const details = [
    context === null
      ? "Context limit unavailable"
      : `Context: ${count(context)} tokens`,
    tokens === null
      ? "Usage unavailable"
      : `Estimated use: ≈${count(tokens)}${
          fraction === null ? "" : ` (${Math.round(fraction * 100)}%)`
        }`,
    ...(usage.requests
      ? [
          `Last input: ${count(usage.lastPromptTokens)} tokens`,
          `Generated in this chat: ${count(usage.completionTokens)} tokens`,
        ]
      : []),
  ].join("\n");
  const circumference = 2 * Math.PI * 9;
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
            strokeDasharray={`${
              Math.min(1, fraction || 0) * circumference
            } ${circumference}`}
            transform="rotate(-90 12 12)"
          />
        </svg>
      </span>
    </Tooltip>
  );
}
