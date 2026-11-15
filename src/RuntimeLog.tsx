import type { AppSnapshot } from "./lib/types";
import { Empty, Panel } from "./ui";

export function RuntimeLog({snapshot}: {snapshot: AppSnapshot | null}) {
  return <Panel title="Runtime log" icon="terminal" className="runtime-log-panel">
    {snapshot?.logs.length ? <div className="log-list">
      {snapshot.logs.slice(-100).map((entry,index) => <div key={`${entry.timestamp}-${index}`}>
        <span style={{color:"var(--muted)"}}>{new Date(entry.timestamp).toLocaleTimeString()} </span>
        <span style={{color:entry.level === "error" ? "var(--danger)" : "var(--muted)"}}>[{entry.level}] </span>{entry.message}
      </div>)}
    </div> : <Empty icon="terminal" title="Nothing to report">The provider’s output will appear here as it starts and serves requests.</Empty>}
  </Panel>;
}
