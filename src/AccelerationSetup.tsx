import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { Button, Modal, bytes } from "./ui";
import {
  accelerationBackendLabel, accelerationBusy, accelerationProgress,
  accelerationStateLabel, type AccelerationStatus,
} from "./lib/acceleration";
import "./acceleration-setup.css";

export interface AccelerationSetupProps {
  status: AccelerationStatus | null;
  onInstall: () => void | Promise<unknown>;
  onCancel: () => void | Promise<unknown>;
  onRestart?: () => void | Promise<unknown>;
  onError?: (error: string) => void;
  disabledReason?: string;
}

type PendingAction = "install" | "cancel" | "restart" | null;

function useAccelerationAction(onError: AccelerationSetupProps["onError"]) {
  const [pending, setPending] = useState<PendingAction>(null);
  const active = useRef(false);
  const run = async (action: Exclude<PendingAction, null>, callback: () => void | Promise<unknown>) => {
    if (active.current) return;
    active.current = true; setPending(action);
    try { await callback(); }
    catch (failure) { onError?.(String(failure)); }
    finally { active.current = false; setPending(null); }
  };
  return {pending, run};
}

function AccelerationProgress({status}: {status: AccelerationStatus}) {
  const progress = accelerationProgress(status);
  const total = status.totalBytes > 0 ? status.totalBytes : status.candidate?.downloadBytes;
  const installing = status.phase === "installing";
  return <div className="acceleration-progress">
    <div className="acceleration-progress-copy"><span role="status" aria-live="polite">{accelerationStateLabel(status)}</span>
      {!installing && <span>{bytes(Math.max(0, status.downloadedBytes))}{total ? ` / ${bytes(total)}` : ""}</span>}
    </div>
    <div className={`acceleration-track${progress === undefined ? " indeterminate" : ""}`}
      role="progressbar" aria-label={installing ? "Installing GPU acceleration" : "GPU acceleration download"}
      aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress === undefined ? undefined : Math.round(progress)}>
      <i style={progress === undefined ? undefined : {width: `${progress}%`}} />
    </div>
  </div>;
}

function AccelerationDetails({status}: {status: AccelerationStatus}) {
  const candidate = status.candidate;
  if (!candidate) return null;
  const busy = accelerationBusy(status);
  const ready = status.phase === "ready";
  return <div className="acceleration-details">
    <p className="acceleration-description">{ready
      ? status.restartRequired ? `Restart the provider to make ${accelerationBackendLabel(candidate.backend)} available.` : `${accelerationBackendLabel(candidate.backend)} is available to the provider.`
      : candidate.description}</p>
    {candidate.deviceNames.length > 0 && <p className="acceleration-devices">{candidate.deviceNames.join(", ")}</p>}
    {busy ? <AccelerationProgress status={status} />
      : !ready && candidate.downloadBytes > 0 ? <p className="acceleration-download-size">Download <span>{bytes(candidate.downloadBytes)}</span></p> : null}
    {status.phase === "error" && status.message && <p className="acceleration-error" role="alert">{status.message}</p>}
  </div>;
}

function AccelerationActions({status, onInstall, onCancel, onRestart, disabledReason, pending, run}: AccelerationSetupProps & {
  status: AccelerationStatus; pending: PendingAction;
  run: (action: Exclude<PendingAction, null>, callback: () => void | Promise<unknown>) => Promise<void>;
}) {
  if (status.phase === "downloading") return <Button busy={pending === "cancel"} disabled={!!pending}
    onClick={() => void run("cancel", onCancel)}>Cancel download</Button>;
  if (status.phase === "installing") return null;
  if (status.phase === "ready") return status.restartRequired && onRestart ? <Button
    icon="refresh" busy={pending === "restart"} disabled={!!pending || !!disabledReason} disabledReason={disabledReason}
    onClick={() => void run("restart", onRestart)}>Restart provider</Button> : null;
  if (status.phase !== "available" && status.phase !== "error") return null;
  return <Button icon="download" variant="primary" busy={pending === "install"}
    disabled={!!pending || !!disabledReason} disabledReason={disabledReason}
    onClick={() => void run("install", onInstall)}>
    {status.phase === "error" ? "Try again" : status.candidate?.downloadBytes === 0 ? "Enable" : "Download and enable"}
  </Button>;
}

/** Inline access remains available even when startup suggestions are dismissed. */
export function AccelerationSettings(props: AccelerationSetupProps) {
  const {pending, run} = useAccelerationAction(props.onError);
  const {status} = props;
  if (!status?.candidate || status.phase === "unavailable") return null;
  const busy = accelerationBusy(status);
  return <section className="surface-inset acceleration-settings" aria-label="GPU acceleration">
    <div className="acceleration-settings-heading">
      <div className={`acceleration-heading${status.phase === "ready" ? " ready" : ""}`}>
        {busy ? <Spinner /> : <Icon name={status.phase === "ready" ? "check" : "gpu"} />}
        <h3>{status.candidate.title}</h3>
      </div>
      <div className="acceleration-actions"><AccelerationActions {...props} status={status} pending={pending} run={run} /></div>
    </div>
    <AccelerationDetails status={status} />
  </section>;
}

export interface AccelerationStartupPromptProps extends AccelerationSetupProps {
  open: boolean;
  onClose: () => void;
  dontAskAgain: boolean;
  onDontAskAgainChange: (value: boolean) => void | Promise<unknown>;
}

/** The host controls once-per-launch and modal priority. Rendering this component
 * never starts a download or changes the provider state. */
export function AccelerationStartupPrompt(props: AccelerationStartupPromptProps) {
  const {pending, run} = useAccelerationAction(props.onError);
  const [preferenceBusy, setPreferenceBusy] = useState(false);
  const preferencePending = useRef(false);
  const {status} = props;
  if (!props.open || !status?.candidate || status.phase === "unavailable") return null;
  const preference = async (value: boolean) => {
    if (preferencePending.current) return;
    preferencePending.current = true; setPreferenceBusy(true);
    try { await props.onDontAskAgainChange(value); }
    catch (failure) { props.onError?.(String(failure)); }
    finally { preferencePending.current = false; setPreferenceBusy(false); }
  };
  return createPortal(<Modal className="acceleration-modal" title={status.candidate.title} onClose={props.onClose}
    footer={<div className="acceleration-modal-footer">
      <label className="acceleration-dismiss-option"><input type="checkbox" checked={props.dontAskAgain}
        disabled={preferenceBusy} onChange={event => void preference(event.target.checked)} />
        <span>Don’t ask again</span>
      </label>
      <div className="acceleration-actions">
        <Button onClick={props.onClose}>{accelerationBusy(status) ? "Run in background" : status.phase === "ready" ? "Done" : "Ignore"}</Button>
        <AccelerationActions {...props} status={status} pending={pending} run={run} />
      </div>
    </div>}>
    <AccelerationDetails status={status} />
  </Modal>, document.body);
}
