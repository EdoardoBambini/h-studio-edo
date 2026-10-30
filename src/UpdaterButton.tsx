import { reportFieldError } from "./FieldErrors";
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { Button, Field, Modal, Panel, Tooltip, bytes } from "./ui";
import { isNative } from "./lib/bridge";
import { appUpdates, publishUpdateStatus, updateProgress, type AppUpdateStatus } from "./lib/updates";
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
    const check = () => appUpdates.check().then(value => { if (alive) setStatus(value); }).catch(() => {});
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
      <button className="rail-button app-update-button" onClick={() => setOpen(true)} aria-label={`Update Llama Deck to ${status.version}`}>
        {busy ? <span className="spinner" /> : <Icon name="download" />}
        <span className="app-update-dot" />
      </button>
    </Tooltip>
    {open && createPortal(<Modal title={`Llama Deck ${status.version}`} className="app-update-modal" onClose={() => { if (!installing) setOpen(false); }}
      description={ready ? "The update is downloaded and verified." : "An app update is available."}
      footer={<><Button onClick={() => setOpen(false)} disabled={installing}>{busy ? "Run in background" : "Later"}</Button>
        <Button icon={ready ? "refresh" : "download"} variant="update-primary" busy={busy || requesting} onClick={run}>
          {installing ? "Installing…" : downloading ? "Downloading…" : ready ? "Restart and install" : "Download update"}
        </Button></>}>
      {(status.notes && !busy && !ready) && <p className="app-update-notes">{status.notes}</p>}
      {(ready || installing) && <p>Installation pauses downloads and stops the provider and any active chat. Llama Deck will reopen when it finishes. Your models and conversations are kept.</p>}
      {downloading && <div className="app-update-progress" role="progressbar" aria-label="Update download" aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress}>
        <div className={`app-update-track${progress === undefined ? " indeterminate" : ""}`}><i style={progress === undefined ? undefined : {width: `${progress}%`}} /></div>
        <small>{bytes(status.downloadedBytes)}{status.totalBytes ? ` / ${bytes(status.totalBytes)}` : ""}</small>
      </div>}
      {(error || status.error) && <p className="app-update-error" role="alert">{error || status.error}</p>}
    </Modal>, document.body)}
  </>;
}

/** Release-only update access. Private repositories require the user's own read credential. */
export function UpdateSettings() {
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);
  const [credentialOpen, setCredentialOpen] = useState(false);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (isNative() && !import.meta.env.DEV) void appUpdates.status().then(setStatus).catch(() => {});
  }, []);
  if (!status?.packaged) return null;
  const run = async (operation: () => Promise<AppUpdateStatus>) => {
    setBusy(true); setError(null);
    try { const value = await operation(); setStatus(value); publishUpdateStatus(value); }
    catch (failure) { if (credentialOpen) reportFieldError("github-token", String(failure)); else setError(String(failure)); }
    finally { setBusy(false); }
  };
  return <Panel title="App updates" icon="download" className="app-update-settings">
    <div className="panel-body">
    {!status.enabled ? <p>Automatic updates are not configured in this build.</p> : <>
      <div className="app-update-settings-row"><div>
        <strong>{status.version ? `Version ${status.version} is available` : "Check for a newer version"}</strong>
        <small>{status.repository ? `GitHub · ${status.repository}` : "Signed HTTPS update channel"}</small>
      </div><Button small busy={busy} icon="refresh" onClick={() => run(appUpdates.check)}>Check for updates</Button></div>
      {status.repository && <div className="app-update-settings-row"><div>
        <strong>Private release access</strong><small>{status.hasCredential ? "A GitHub credential is saved on this computer." : "Only needed for a private repository."}</small>
      </div><div className="app-update-settings-actions">{status.hasCredential && <Button small onClick={() => run(() => appUpdates.setCredential(null))} disabled={busy}>Remove credential</Button>}
        <Button small onClick={() => setCredentialOpen(true)} disabled={busy}>{status.hasCredential ? "Change token" : "Add token"}</Button></div></div>}
      {(error || status.error) && <p className="app-update-error" role="alert">{error || status.error}</p>}
    </>}
    {credentialOpen && createPortal(<Modal title="Private release access" className="app-update-modal" onClose={() => { if (!busy) { setCredentialOpen(false); setToken(""); } }}
      description="Use your own GitHub token to read releases you can access."
      footer={<><Button disabled={busy} onClick={() => {setCredentialOpen(false); setToken("");}}>Cancel</Button><Button busy={busy} disabled={!token.trim()} onClick={() => run(async () => {
        await appUpdates.setCredential(token.trim()); setToken(""); setCredentialOpen(false); return appUpdates.check();
      })}>Save token</Button></>}>
      <p>In GitHub Settings → Developer settings → Fine-grained personal access tokens, select <strong>{status.repository}</strong> and allow read access to <strong>Contents</strong>.</p>
      <Field label="GitHub token"><input id="github-token" className="text-input" type="password" autoComplete="off" spellCheck={false} value={token} onChange={event => setToken(event.target.value)} placeholder="github_pat_…" /></Field>
      <p>The token is saved in protected local storage. It is never included in the app or sent to a model.</p>
      {error && <p className="app-update-error" role="alert">{error}</p>}
    </Modal>, document.body)}
    </div>
  </Panel>;
}
