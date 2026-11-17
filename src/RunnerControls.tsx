import type {
  AppSnapshot,
  SystemServiceStatus,
  RunnerModel,
  Settings,
  ScannedModel,
} from "./lib/types";
import { runnerControlState } from "./lib/runnerControls";
import { loadPercent, modelLoadSuffix } from "./lib/modelLoadProgress";
import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { ControlHint } from "./ui";
import { api } from "./lib/bridge";
import { ProviderControlPanel } from "./ProviderControlPanel";

/** One control surface for the runner, regardless of its process owner. */
export function RunnerControls({
  runner,
  service,
  models = [],
  native,
  busy = false,
  operation,
  blockedReason,
  remoteDeviceName,
  settings, library = [], onNotify = () => {}, onRefresh, onManageModels, panelOpenRequest = 0,
}: {
  runner: AppSnapshot["runner"] | null | undefined;
  service: Pick<SystemServiceStatus, "active"> | null | undefined;
  models?: RunnerModel[];
  native: boolean;
  busy?: boolean;
  operation?: "starting" | "stopping" | null;
  blockedReason?: string;
  remoteDeviceName?: string;
  settings?: Settings;
  library?: AppSnapshot["library"];
  onNotify?: (message: string, error?: boolean) => void;
  onRefresh?: () => void | Promise<void>;
  onManageModels?: (model?: ScannedModel) => void;
  panelOpenRequest?: number;
}) {
  const [panelOpen, setPanelOpen] = useState(false);
  useEffect(() => { if (native && panelOpenRequest > 0) setPanelOpen(true); }, [panelOpenRequest, native]);
  const [panelOperation, setPanelOperation] = useState<"starting" | "stopping" | null>(null);
  const controlProvider = async (action: "starting" | "stopping") => {
    if (panelOperation) return;
    setPanelOperation(action);
    try {
      await (action === "starting" ? api.startRunner() : api.stopRunner());
      await onRefresh?.();
    } catch (error) { onNotify(String(error), true); }
    finally { setPanelOperation(null); }
  };
  const statusId = useId();
  const { running, runnerReady, transitioning } = runnerControlState(
    runner,
    service
  );
  const state = runner?.state || "checking";
  const effectiveOperation = panelOperation || operation;
  const isStopping = effectiveOperation
    ? effectiveOperation === "stopping"
    : state === "stopping" ||
      (busy && running && !["starting", "loading"].includes(state));
  const changing = busy || transitioning || !!panelOperation;
  const modelTransition =
    models.find((model) => model.state === "unloading") ||
    models.find((model) => model.state === "loading");
  const loadedModels = models.filter(model => ["loaded", "running"].includes(model.state));
  const loaded = loadedModels[0];
  const imageJob = runner?.imageJob;
  const modelStatus = imageJob ? `Generating ${imageJob.modelName}` : modelTransition
    ? `${modelTransition.state === "unloading" ? "Unloading" : "Loading"} ${
        modelTransition.name || modelTransition.id
      }${modelTransition.state === "loading" ? modelLoadSuffix(modelTransition.loadProgress, modelTransition.loadStage) : ""}`
    : loadedModels.length > 1 ? `${loadedModels.length} models ready` : loaded
    ? `${loaded.name || loaded.id} ready`
    : "Provider online";
  const status = !native
    ? "Browser preview"
    : changing
    ? isStopping
      ? "Stopping"
      : state === "loading"
      ? modelTransition ? modelStatus : "Loading"
      : "Starting"
    : runnerReady
    ? modelStatus
    : state === "error"
    ? "Error"
    : running
    ? "Running"
    : state === "checking"
    ? "Checking"
    : "Provider stopped";
  const reason = !native ? "Open the desktop app to control the provider." : undefined;
  const nativeLoadPercent = modelTransition?.state === "loading" ? loadPercent(modelTransition.loadProgress) : undefined;
  const percentSuffix = nativeLoadPercent === undefined ? "" : ` ${nativeLoadPercent}%`;
  const splitProgress = !!percentSuffix && status.endsWith(percentSuffix);
  const action = "Control panel";
  const canRoll = true;
  const control = (
    <button
      type="button"
      className={`runner-status-button ${canRoll ? "has-action-roll" : ""} ${
        runnerReady && !changing ? "is-online" : ""
      } ${runnerReady && !changing && (loaded || imageJob) && !modelTransition ? "is-model-loaded" : ""
      } ${changing || modelTransition ? "is-transitioning" : ""} ${
        state === "error" ? "is-error" : ""
      }`}
      onClick={() => setPanelOpen(true)}
      disabled={!!reason}
      aria-label="Open provider control panel"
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
        <span className={`runner-tag-state${splitProgress ? " has-load-percent" : ""}`}>{splitProgress ? <>
          <span className="native-load-label">{status.slice(0, -percentSuffix.length)}</span>
          <span className="native-load-percent">{nativeLoadPercent}%</span>
        </> : status}</span>
        <span className="runner-tag-action">{action}</span>
      </span>

    </button>
  );
  return (
    <div className="runner-controls" role="group" aria-label="Provider controls">
      {reason ? <ControlHint reason={reason}>{control}</ControlHint> : control}
      {panelOpen && createPortal(<ProviderControlPanel
        snapshot={runner ? {runner, library} : null} settings={settings} deviceName={remoteDeviceName}
        busy={busy || transitioning || !!panelOperation || !!blockedReason}
        onStart={() => controlProvider("starting")} onStop={() => controlProvider("stopping")}
        onRefresh={onRefresh} onNotify={onNotify} onClose={() => setPanelOpen(false)}
        onManageModels={onManageModels ? model => { setPanelOpen(false); onManageModels(model); } : undefined}
      />, document.body)}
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
