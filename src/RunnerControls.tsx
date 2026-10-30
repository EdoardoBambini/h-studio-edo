import type {
  AppSnapshot,
  SystemServiceStatus,
  RunnerModel,
} from "./lib/types";
import { runnerControlState } from "./lib/runnerControls";
import { useId } from "react";
import { ControlHint } from "./ui";

/** One control surface for the runner, regardless of its process owner. */
export function RunnerControls({
  runner,
  service,
  models = [],
  native,
  busy = false,
  operation,
  blockedReason,
  onToggle,
}: {
  runner: AppSnapshot["runner"] | null | undefined;
  service: Pick<SystemServiceStatus, "active"> | null | undefined;
  models?: RunnerModel[];
  native: boolean;
  busy?: boolean;
  operation?: "starting" | "stopping" | null;
  blockedReason?: string;
  onToggle: () => void;
}) {
  const statusId = useId();
  const { running, runnerReady, transitioning } = runnerControlState(
    runner,
    service
  );
  const state = runner?.state || "checking";
  const isStopping = operation
    ? operation === "stopping"
    : state === "stopping" ||
      (busy && running && !["starting", "loading"].includes(state));
  const changing = busy || transitioning;
  const modelTransition =
    models.find((model) => model.state === "unloading") ||
    models.find((model) => model.state === "loading");
  const loaded = models.find((model) =>
    ["loaded", "running"].includes(model.state)
  );
  const modelStatus = modelTransition
    ? `${modelTransition.state === "unloading" ? "Unloading" : "Loading"} ${
        modelTransition.name || modelTransition.id
      }`
    : loaded
    ? `${loaded.name || loaded.id} loaded`
    : "Provider online";
  const status = !native
    ? "Browser preview"
    : changing
    ? isStopping
      ? "Stopping"
      : state === "loading"
      ? "Loading"
      : "Starting"
    : runnerReady
    ? modelStatus
    : state === "error"
    ? "Error"
    : running
    ? "Running"
    : state === "checking"
    ? "Checking"
    : "Start provider";
  const reason = !native
    ? "Open the desktop app to control the provider."
    : changing
    ? "The provider is changing state."
    : blockedReason;
  const action = changing
    ? `${status} provider`
    : running
    ? "Stop provider"
    : "Start provider";
  const canRoll = status !== (changing ? status : action);
  const control = (
    <button
      type="button"
      className={`runner-status-button ${canRoll ? "has-action-roll" : ""} ${
        runnerReady && !changing ? "is-online" : ""
      } ${runnerReady && !changing && loaded && !modelTransition ? "is-model-loaded" : ""
      } ${changing || modelTransition ? "is-transitioning" : ""} ${
        state === "error" ? "is-error" : ""
      }`}
      onClick={onToggle}
      disabled={!!reason}
      aria-label={action}
      aria-describedby={statusId}
      aria-busy={changing || !!modelTransition}
    >
      <span
        aria-hidden="true"
        className={`dot ${
          runnerReady && !changing ? "" : state === "error" ? "red" : "gray"
        }`}
      />
      <span className="runner-tag-text" aria-hidden="true">
        <span className="runner-tag-state">{status}</span>
        <span className="runner-tag-action">{changing ? status : action}</span>
      </span>
    </button>
  );
  return (
    <div className="runner-controls" role="group" aria-label="Provider controls">
      {reason ? <ControlHint reason={reason}>{control}</ControlHint> : control}
      <span
        id={statusId}
        className="runner-status-announcement"
        role="status"
        aria-live="polite"
      >
        {status}
      </span>
    </div>
  );
}
