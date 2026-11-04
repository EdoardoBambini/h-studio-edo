import { Spinner } from "./Spinner";
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { Button, Modal, Panel, Tooltip, bytes } from "./ui";
import { isNative } from "./lib/bridge";
import { appUpdates, checkAppUpdateAutomatically, publishUpdateStatus, updateProgress, type AppUpdateStatus } from "./lib/updates";
import "./UpdaterButton.css";

/** Mounted once in the rail. The native backend also enforces packaged-only checks. */
export function UpdaterButton() {
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);
  const [open, setOpen] = useState(false);
  const [requesting, setRequesting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isNative() || import.meta.env.DEV) return;
    let alive = true;
    const check = () => checkAppUpdateAutomatically().then(value => { if (alive) {setStatus(value);publishUpdateStatus(value);} }).catch(() => {});
    const timeout = window.setTimeout(check, 3000);
    const interval = window.setInterval(check, 60 * 60 * 1000);
    const changed = (event: Event) => setStatus((event as CustomEvent<AppUpdateStatus>).detail);
    window.addEventListener("app-updates-changed", changed);
    return () => { alive = false; window.clearTimeout(timeout); window.clearInterval(interval); window.removeEventListener("app-updates-changed", changed); };
  }, []);
  const busy = status?.phase === "downloading" || status?.phase === "installing";
  useEffect(() => {
    if (!busy) return;
    let alive = true;
    const interval = window.setInterval(() => {
      appUpdates.status().then(value => { if (alive) setStatus(value); }).catch(() => {});
    }, 350);
    return () => { alive = false; window.clearInterval(interval); };
  }, [busy]);

  if (!status?.enabled || !status.version) return null;
  const ready = status.phase === "ready";
  const installing = status.phase === "installing";
  const downloading = status.phase === "downloading";
  const progress = updateProgress(status);
  const run = async () => {
    setRequesting(true);
    setError(null);
    // Polling starts before download completes, keeping the rest of the app responsive.
    if (!ready) setStatus(previous => previous && { ...previous, phase: "downloading", downloadedBytes: 0, totalBytes: null, error: null });
    else setStatus(previous => previous && { ...previous, phase: "installing", error: null });
    try { setStatus(await (ready ? appUpdates.install() : appUpdates.download())); }
    catch (failure) {
      setError(String(failure));
      setStatus(await appUpdates.status().catch(() => status));
    } finally { setRequesting(false); }
  };
  return <>
    <Tooltip content={ready ? "Update ready to install" : `Download update ${status.version}`} side="right">
      <button className="rail-button app-update-button" onClick={() => setOpen(true)} aria-label={`Update hStudio to ${status.version}`}>
        {busy ? <Spinner /> : <Icon name="download" />}
        <span className="app-update-dot" />
      </button>
    </Tooltip>
    {open && createPortal(<Modal title={`hStudio ${status.version}`} className="app-update-modal" onClose={() => { if (!installing) setOpen(false); }}
      description={ready ? "The update is downloaded and verified." : "An app update is available."}
      footer={<><Button onClick={() => setOpen(false)} disabled={installing}>{busy ? "Run in background" : "Later"}</Button>
        <Button icon={ready ? "refresh" : "download"} variant="update-primary" busy={busy || requesting} onClick={run}>
          {installing ? "Installing…" : downloading ? "Downloading…" : ready ? "Restart and install" : "Download update"}
        </Button></>}>
      {(status.notes && !busy && !ready) && <p className="app-update-notes">{status.notes}</p>}
      {(ready || installing) && <p>Installation pauses downloads and stops the provider and any active chat. hStudio will reopen when it finishes. Your models and conversations are kept.</p>}
      {downloading && <div className="app-update-progress" role="progressbar" aria-label="Update download" aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress}>
        <div className={`app-update-track${progress === undefined ? " indeterminate" : ""}`}><i style={progress === undefined ? undefined : {width: `${progress}%`}} /></div>
        <small>{bytes(status.downloadedBytes)}{status.totalBytes ? ` / ${bytes(status.totalBytes)}` : ""}</small>
      </div>}
      {(error || status.error) && <p className="app-update-error" role="alert">{error || status.error}</p>}
    </Modal>, document.body)}
  </>;
}

/** Packaged builds use the public signed release channel. */
export function UpdateSettings() {
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isNative() || import.meta.env.DEV) return;
    let active = true, checking = false;
    const check = async () => {
      if (checking || document.hidden) return;
      checking = true; if (active) {setBusy(true);setError(null);}
      try { const value = await checkAppUpdateAutomatically(); if (active) {setStatus(value);publishUpdateStatus(value);} }
      catch (failure) {if (active) setError(String(failure));}
      finally {checking = false;if (active) setBusy(false);}
    };
    const changed = (event: Event) => {if (active) setStatus((event as CustomEvent<AppUpdateStatus>).detail);};
    const focus = () => {void check();};
    void appUpdates.status().then(value => {if (active) setStatus(value);}).catch(() => {});
    void check();
    const timer = setInterval(focus, 60 * 60 * 1000);
    window.addEventListener("app-updates-changed", changed); window.addEventListener("focus", focus); document.addEventListener("visibilitychange", focus);
    return () => {active = false;clearInterval(timer);window.removeEventListener("app-updates-changed", changed);window.removeEventListener("focus", focus);document.removeEventListener("visibilitychange", focus);};
  }, []);
  if (!status?.packaged) return null;
  return <Panel title="App updates" icon="download" className="app-update-settings">
    <div className="panel-body">
      {!status.enabled ? <p>Automatic updates are not configured in this build.</p> : <>
        <div className="app-update-settings-row"><div>
          <strong>{busy ? "Checking for updates…" : error || status.error ? "Unable to check for updates" : status.version ? `Version ${status.version} is available` : "Up to date"}</strong>
          <small>Updates are downloaded and verified before installation.</small>
        </div>{busy && <Spinner/>}</div>
        {(error || status.error) && <p className="app-update-error" role="alert">{error || status.error}</p>}
      </>}
    </div>
  </Panel>;
}
