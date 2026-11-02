import { Spinner } from "./Spinner";
import type { ChatIndicator } from "./lib/chatIndicators";
export function ActivityIndicator({ state, badge = false }: { state?: ChatIndicator; badge?: boolean }) {
  if (!state) return null;
  if (state === "working") return <Spinner className={`activity-indicator working${badge ? " is-badge" : ""}`} label="Working" />;
  return <span className={`activity-indicator ${state}${badge ? " is-badge" : ""}`}
    role="status" aria-label={state === "error" ? "Unread error" : "Unread response"} />;
}
