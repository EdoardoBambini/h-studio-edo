import type { ChatIndicator } from "./lib/chatIndicators";
export function ActivityIndicator({ state, badge = false }: { state?: ChatIndicator; badge?: boolean }) {
  if (!state) return null;
  return <span className={`activity-indicator ${state}${badge ? " is-badge" : ""}`}
    role="status" aria-label={state === "working" ? "Working" : state === "error" ? "Unread error" : "Unread response"} />;
}
