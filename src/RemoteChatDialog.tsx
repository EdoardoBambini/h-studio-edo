import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type { RemoteChatPairing, RemoteChatStatus } from "./lib/types";
import { copyText } from "./lib/remoteChatTransport";
import { Badge, Button, Modal, Notice, relativeTime } from "./ui";
import "./remote-chat.css";

export function RemoteChatDialog({onClose, onEnabledChange, onNotify}: {
  onClose: () => void;
  onEnabledChange: (enabled: boolean) => Promise<RemoteChatStatus>;
  onNotify: (text: string, error?: boolean) => void;
}) {
  const [status, setStatus] = useState<RemoteChatStatus | null>(null);
  const [pairing, setPairing] = useState<RemoteChatPairing | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const refresh = () => api.chatRemoteStatus().then(setStatus).catch((e) => setError(String(e)));
  useEffect(() => {
    let live = true;
    const poll = () => void api.chatRemoteStatus().then((value) => { if (live) setStatus(value); }).catch((e) => { if (live) setError(String(e)); });
    poll();
    const timer = setInterval(poll, 5000);
    return () => { live = false; clearInterval(timer); };
  }, []);
  const operation = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true); setError(null);
    try { await work(); } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  const expired = pairing && new Date(pairing.expiresAt).getTime() <= Date.now();
  return <Modal title="Chat remotely" description="Use this computer’s chat from a browser on your local network." className="remote-chat-dialog" onClose={onClose}>
    {error && <Notice tone="error">{error}</Notice>}
    {!status ? <p className="form-help">Checking chat sharing…</p> : !status.enabled ? <div className="remote-chat-enable">
      <p>Conversations, models and tools run on this computer. Pair each browser before it can access your chats.</p>
      <Button variant="primary" icon="globe" busy={busy} onClick={() => void operation(async () => setStatus(await onEnabledChange(true)))}>Enable remote chat</Button>
    </div> : <>
      <div className="remote-chat-status"><Badge tone={status.running ? "success" : ""}>{status.running ? "Sharing on local network" : "Not available"}</Badge><Button small busy={busy} onClick={() => void operation(async () => { setStatus(await onEnabledChange(false)); setPairing(null); })}>Turn off</Button></div>
      <p>Keep this app running. Local chat uses HTTP; pair devices only on a network you trust.</p>
      {status.error && <Notice tone="error">{status.error}</Notice>}
      {!status.running ? <Button small icon="refresh" onClick={() => void refresh()}>Check again</Button> : <>
        <div className="remote-chat-addresses">{status.urls.map((url) => {
          let local = false;
          try { local = ["127.0.0.1", "localhost", "[::1]"].includes(new URL(url).hostname); } catch { /* A server-reported URL remains copyable. */ }
          return <div className="remote-chat-address" key={url}><div><span>{local ? "On this computer" : "On another device"}</span><code>{url}</code></div><Button small icon="copy" ariaLabel="Copy chat address" onClick={() => void copyText(url).then(() => onNotify("Address copied.")).catch((e) => onNotify(String(e), true))}/></div>;
        })}</div>
        <div className="remote-chat-pairing">
          {pairing && !expired ? <>
            <img alt="Scan to pair this browser with Llama Deck" width="168" height="168" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(pairing.qrSvg)}`}/>
            <div><h3>Pair a device</h3><p>Scan the code, or open a network address above and enter:</p><strong className="remote-chat-code">{pairing.code}</strong><small>Expires at {new Date(pairing.expiresAt).toLocaleTimeString([], {hour: "2-digit", minute: "2-digit"})}</small><Button small icon="copy" onClick={() => void copyText(pairing.url).then(() => onNotify("Pairing link copied.")).catch((e) => onNotify(String(e), true))}>Copy pairing link</Button></div>
          </> : <div><h3>{expired ? "Pairing code expired" : "Pair a device"}</h3><p>A paired browser can use your chats and tools with the permissions selected in each chat.</p><Button small icon="plus" busy={busy} onClick={() => void operation(async () => setPairing(await api.chatRemotePairing()))}>{expired ? "Create another code" : "Create pairing code"}</Button></div>}
        </div>
      </>}
      {status.devices.length > 0 && <section className="remote-chat-devices"><h3>Paired devices</h3>{status.devices.map((device) => <div className="remote-chat-device" key={device.id}><div><span>{device.label || "Browser"}</span><small>Last used {relativeTime(device.lastSeenAt)}</small></div><Button small icon="close" ariaLabel={`Revoke ${device.label || "browser"}`} disabled={busy} onClick={() => void operation(async () => setStatus(await api.chatRemoteRevoke(device.id)))}>Revoke</Button></div>)}</section>}
    </>}
  </Modal>;
}
