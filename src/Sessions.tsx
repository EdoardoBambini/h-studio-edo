import type { AppSnapshot, Settings } from "./lib/types";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  Notice,
  PageHeading,
  Panel,
  StatCard,
  number,
  relativeTime,
} from "./ui";
export function Sessions({
  snapshot,
  native,
  onRefresh,
}: {
  snapshot: AppSnapshot | null;
  settings: Settings;
  native: boolean;
  notify: (text: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
}) {
  const processing =
    snapshot?.slots.filter((s) =>
      ["processing", "generating", "busy"].includes(s.state),
    ) || [];
  const slots = snapshot?.slots || [];
  return (
    <>
      <PageHeading
        title="Inference activity"
        description="A live view of work moving through your local runner."
      >
        <Button
          icon="refresh"
          disabled={!native}
          onClick={() => void onRefresh()}
        >
          Refresh
        </Button>
      </PageHeading>
      <div className="grid stats">
        <StatCard
          label="Processing requests"
          value={
            snapshot
              ? number(snapshot.metrics.requestsProcessing ?? processing.length)
              : "—"
          }
          icon="activity"
          foot="Requests currently using the runner"
        />
        <StatCard
          label="Queued requests"
          value={number(snapshot?.metrics.requestsDeferred)}
          icon="clock"
          foot="Waiting for an available slot"
        />
        <StatCard
          label="Generation rate"
          value={number(snapshot?.metrics.generationTokensPerSecond, 1)}
          unit="tok/s"
          icon="bolt"
          foot="Average generation rate"
        />
        <StatCard
          label="Generated tokens"
          value={number(snapshot?.metrics.totalGeneratedTokens)}
          icon="layers"
          foot="Total reported by this runtime"
        />
      </div>
      <div className="dashboard-grid">
        <Panel
          title="Inference slots"
          icon="activity"
          action={<Badge tone="neutral">{slots.length} available</Badge>}
        >
          {slots.length ? (
            <div>
              {slots.map((slot) => (
                <div className="slot-card" key={slot.id}>
                  <div className="slot-title">
                    <strong>Slot {slot.id}</strong>
                    <Badge
                      tone={
                        ["processing", "generating", "busy"].includes(
                          slot.state,
                        )
                          ? "success"
                          : "neutral"
                      }
                    >
                      {slot.state}
                    </Badge>
                  </div>
                  <div className="slot-detail">
                    <div
                      style={{
                        color: "#cdcdcd",
                        marginBottom: 10,
                        overflowWrap: "anywhere",
                      }}
                    >
                      {slot.modelId || "No model assigned"}
                    </div>
                    <div
                      className="info-grid"
                      style={{
                        marginBottom: 0,
                        paddingBottom: 0,
                        borderBottom: 0,
                      }}
                    >
                      <div>
                        <dt>Prompt tokens</dt>
                        <dd>{number(slot.promptTokens)}</dd>
                      </div>
                      <div>
                        <dt>Generated tokens</dt>
                        <dd>{number(slot.generatedTokens)}</dd>
                      </div>
                      <div>
                        <dt>Generation</dt>
                        <dd>
                          {slot.tokensPerSecond != null
                            ? `${number(slot.tokensPerSecond, 1)} tok/s`
                            : "—"}
                        </dd>
                      </div>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <Empty icon="activity" title="No slot telemetry yet">
              Start the runner and send a request from your coding agent. Slots
              appear when llama.cpp exposes them.
            </Empty>
          )}
        </Panel>
        <div className="stack">
          <div className="quick-card">
            <Icon name="message" />
            <div>
              <h3>Your harness owns the conversation</h3>
              <p>
                These are inference slots, rather than saved chats. OpenCode, Pi
                and other clients keep their own sessions, project files and
                conversation history.
              </p>
            </div>
          </div>
          <Panel title="Reading these metrics" icon="info">
            <div className="panel-body">
              <p className="status-description">
                Token rates describe model inference. End-to-end response time
                also includes model loading, prompt processing, queues, network
                transport and work performed by the client.
              </p>
              <div className="metric-grid">
                <div>
                  <span>Source</span>
                  <strong>{snapshot?.metrics.source || "Not available"}</strong>
                </div>
                <div>
                  <span>Last sample</span>
                  <strong>
                    {snapshot ? relativeTime(snapshot.timestamp) : "—"}
                  </strong>
                </div>
              </div>
            </div>
          </Panel>
        </div>
      </div>
      <div style={{ height: 22 }} />
      <Panel
        title="Runtime log"
        icon="terminal"
        action={<Badge tone="neutral">Most recent events</Badge>}
      >
        {snapshot?.logs.length ? (
          <div className="log-list">
            {snapshot.logs.slice(-100).map((entry, i) => (
              <div key={`${entry.timestamp}-${i}`}>
                <span style={{ color: "#707070" }}>
                  {new Date(entry.timestamp).toLocaleTimeString()}{" "}
                </span>
                <span
                  style={{
                    color: entry.level === "error" ? "#eab6a8" : "#a3a3a3",
                  }}
                >
                  [{entry.level}]{" "}
                </span>
                {entry.message}
              </div>
            ))}
          </div>
        ) : (
          <Empty icon="terminal" title="Nothing to report">
            The bundled runner’s output will appear here as it starts and serves
            requests.
          </Empty>
        )}
      </Panel>
      <div style={{ marginTop: 22 }}>
        <Notice>
          Missing metrics are shown as a dash. GPU telemetry and slot details
          depend on the platform and runtime support.
        </Notice>
      </div>
    </>
  );
}
