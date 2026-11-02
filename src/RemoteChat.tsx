import { useCallback, useEffect, useRef, useState } from "react";
import { CapturedScrollbars } from "./CapturedScrollbars";
import { Harness } from "./Harness";
import { api, DEFAULT_SETTINGS } from "./lib/bridge";
import { advanceRemoteChatSession, chatResponse } from "./lib/remoteChatTransport";
import { observeRemoteChatViewport } from "./lib/remoteChatViewport";
import type { RemoteChatBootstrap, RemoteChatUnavailable } from "./lib/types";
import { Button, Field, Notice } from "./ui";
import { Icon } from "./icons";
import { BrandMark } from "./BrandMark";
import { PresenceList } from "./Presence";
import { FieldErrors } from "./FieldErrors";
import { useAppTheme } from "./lib/theme";
import "./typography.css";
import "./styles.css";
import "./runner-controls.css";
import "./remote-chat.css";
import "./theme.css";

function initialCode() {
  const code = new URLSearchParams(window.location.hash.slice(1)).get("pair") || "";
  // Pairing secrets never remain in the address bar or browser history.
  if (window.location.hash) window.history.replaceState(null, "", window.location.pathname);
  return code;
}
const pairingCode = initialCode();
function browserLabel() {
  const agent = navigator.userAgent;
  if (/iPhone|iPad/.test(agent)) return /iPad/.test(agent) ? "iPad" : "iPhone";
  if (/Android/.test(agent)) return "Android browser";
  if (/Mac/.test(agent)) return "Mac browser";
  if (/Windows/.test(agent)) return "Windows browser";
  return "Browser";
}

export default function RemoteChat() {
  const [bootstrap, setBootstrap] = useState<RemoteChatBootstrap | null>(null);
  useAppTheme(bootstrap?.settings.theme);
  const [unavailable, setUnavailable] = useState<RemoteChatUnavailable | null>(null);
  const [checked, setChecked] = useState(false);
  const [code, setCode] = useState(pairingCode);
  const [label, setLabel] = useState(browserLabel);
  const [pairing, setPairing] = useState(false);
  const [providerOperation, setProviderOperation] = useState<"starting" | "stopping" | null>(null);
  const [connected, setConnected] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [sidebar, setSidebar] = useState(() => window.innerWidth > 760);
  const chatControls = useRef<{newChat: () => void}>(null);
  const [chatView, setChatView] = useState({title: "New chat", project: "", canCreate: false});
  const [toasts, setToasts] = useState<{id: number; text: string; error: boolean}[]>([]);
  const request = useRef(false);
  const active = useRef(true);
  const generation = useRef(0);
  const notify = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((items) => [...items.slice(-2), {id, text, error}]);
    setTimeout(() => setToasts((items) => items.filter((item) => item.id !== id)), 6500);
  }, []);
  const refresh = useCallback(async () => {
    if (request.current) return;
    request.current = true;
    const epoch = generation.current;
    try {
      const response = await fetch("/chat/api/bootstrap", {credentials: "same-origin", cache: "no-store"});
      // Pairing can start a new request while this poll is still in flight.
      // Its old authentication result must not revoke the new device session.
      if (!active.current || epoch !== generation.current) return;
      if (response.status === 401) {
        if (active.current) { setBootstrap(null); setUnavailable(null); setError(null); }
        return;
      }
      const value = await chatResponse<RemoteChatBootstrap>(response);
      if (active.current && epoch === generation.current) {
        setBootstrap(value); setUnavailable(null); setConnected(true); setError(null);
      }
    } catch (e) {
      if (active.current && epoch === generation.current) { setConnected(false); setError(e instanceof Error ? e.message : String(e)); }
    } finally {
      if (epoch === generation.current) request.current = false;
      if (active.current && epoch === generation.current) setChecked(true);
    }
  }, []);
  useEffect(() => {
    active.current = true;
    void refresh();
    const timer = setInterval(() => void refresh(), 4000);
    const auth = () => { generation.current++; advanceRemoteChatSession(); request.current = false; setBootstrap(null); setError("This device is no longer paired. Enter a new code from the desktop app."); };
    const limitation = (event: Event) => {
      const value = (event as CustomEvent<RemoteChatUnavailable>).detail;
      if (!value) return;
      setUnavailable(value);
    };
    const disconnected = () => setConnected(false);
    const sync = () => { setConnected(true); void refresh(); };
    const visibility = () => { if (!document.hidden) void refresh(); };
    window.addEventListener("h-studio-chat-unavailable", limitation);
    window.addEventListener("h-studio-chat-auth-required", auth);
    window.addEventListener("h-studio-chat-stream-error", disconnected);
    window.addEventListener("h-studio-chat-resync", sync);
    document.addEventListener("visibilitychange", visibility);
    return () => { active.current = false; clearInterval(timer); window.removeEventListener("h-studio-chat-unavailable", limitation); window.removeEventListener("h-studio-chat-auth-required", auth); window.removeEventListener("h-studio-chat-stream-error", disconnected); window.removeEventListener("h-studio-chat-resync", sync); document.removeEventListener("visibilitychange", visibility); };
  }, [refresh]);
  useEffect(() => {
    const root = document.documentElement;
    root.classList.add("remote-chat-document");
    return () => root.classList.remove("remote-chat-document");
  }, []);
  useEffect(() => {
    if (bootstrap && !unavailable) return observeRemoteChatViewport();
  }, [!!bootstrap, !!unavailable]);
  const pair = async () => {
    if (pairing) return;
    setPairing(true); setError(null);
    try {
      await chatResponse(await fetch("/chat/pair", {method: "POST", credentials: "same-origin", headers: {"Content-Type": "application/json"}, body: JSON.stringify({code: code.trim(), label: label.trim() || browserLabel()})}));
      setCode(""); generation.current++; advanceRemoteChatSession();
      // A previous unauthenticated poll may still be in flight.
      request.current = false;
      await refresh();
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setPairing(false); }
  };
  const start = async () => {
    if (providerOperation) return;
    const stop = !!bootstrap?.snapshot.runner && (bootstrap.snapshot.runner.active ?? ["ready", "running"].includes(bootstrap.snapshot.runner.state));
    setProviderOperation(stop ? "stopping" : "starting");
    try { if (stop) await api.stopRunner(); else await api.startRunner(); await refresh(); }
    catch (e) { notify(e instanceof Error ? e.message : String(e), true); }
    finally { setProviderOperation(null); }
  };
  const settings = bootstrap && {...DEFAULT_SETTINGS, ...bootstrap.settings, remoteChat: {...DEFAULT_SETTINGS.remoteChat, ...bootstrap.settings.remoteChat}};
  const runner = bootstrap?.snapshot.runner;
  const running = !!runner && (runner.active ?? ["ready", "running"].includes(runner.state));
  return <div className={`remote-chat-app${bootstrap && !unavailable ? " is-conversation" : " is-pairing"}${sidebar ? " sidebar-open" : ""}`}>
    <CapturedScrollbars showScrollbars={false}/>
    <FieldErrors />
    {unavailable ? <main className="remote-chat-pair-screen remote-chat-unavailable"><div className="remote-chat-pair-form" role="status">
      <div className="remote-chat-pair-icon"><BrandMark/></div><h1>{unavailable.title}</h1><p>{unavailable.message}</p>
      {unavailable.guideUrl && <a href={unavailable.guideUrl} target="_blank" rel="noopener noreferrer">How to resolve this on {unavailable.hostName || "the provider computer"}</a>}
    </div></main> : bootstrap && settings ? <>
      <header className="remote-chat-floating-controls">
        <Button small icon={sidebar ? "panelLeftClose" : "panelLeftOpen"} ariaLabel={sidebar ? "Hide chats" : "Show chats"} onClick={() => setSidebar((value) => !value)}/>
        <div className="remote-chat-session-status" role="status">
          <small><i className={`dot${connected ? "" : " gray"}`}/>{connected ? "Connected" : "Reconnecting…"}</small>
          <span className="remote-chat-device-name"><Icon name="monitor"/><b>{bootstrap.hostName || "hStudio"}</b></span>
          <span className="remote-chat-conversation-name">{chatView.project ? `${chatView.project} - ${chatView.title}` : chatView.title}</span>
        </div>
        <Button small icon="compose" ariaLabel="New chat" disabled={!chatView.canCreate} onClick={() => { chatControls.current?.newChat(); if (window.innerWidth <= 760) setSidebar(false); }}/>
      </header>
      <main className="remote-chat-main" onClickCapture={(event) => { if (window.innerWidth <= 760 && (event.target as HTMLElement).closest(".agent-session-item,.agent-sessions > .button")) setSidebar(false); }}>
        {sidebar && <button className="remote-chat-sidebar-backdrop" aria-label="Close chats" onClick={() => setSidebar(false)}/>}
        <Harness remote remoteDeviceName={bootstrap.hostName || "hStudio"} remoteControlsRef={chatControls} onRemoteViewChange={setChatView} runnerModels={bootstrap.snapshot.models} externalModelsSnapshot={bootstrap.externalModels} native settings={settings} library={bootstrap.snapshot.library || []} running={running} runner={runner} runnerBusy={!!providerOperation || runner?.state === "starting" || runner?.state === "stopping"} runnerOperation={providerOperation} onStartRunner={() => void start()} onNotify={notify} sidebarOpen={sidebar}/>
      </main>
    </> : <main className="remote-chat-pair-screen"><form className="remote-chat-pair-form" onSubmit={(event) => { event.preventDefault(); void pair(); }}>
      <div className="remote-chat-pair-icon"><BrandMark/></div><h1>hStudio</h1><p>{checked ? "Enter the pairing code from Chat sharing in the desktop app." : "Connecting to chat…"}</p>
      {error && <Notice tone="error">{error}</Notice>}
      {checked && <><Field label="Pairing code"><input aria-label="Pairing code" className="text-input remote-chat-code-input" autoComplete="one-time-code" autoCapitalize="characters" spellCheck={false} value={code} onChange={(event) => setCode(event.target.value)} placeholder="Pairing code"/></Field><Field label="Device name"><input aria-label="Device name" className="text-input" value={label} maxLength={80} onChange={(event) => setLabel(event.target.value)} autoComplete="off"/></Field><Button type="submit" variant="primary" busy={pairing} disabled={!code.trim()}>Connect</Button></>}
    </form></main>}
    <div className="toast-stack" aria-live="polite"><PresenceList items={toasts} gap={9}>{(toast) => <div className={`toast${toast.error ? " error" : ""}`}><Icon name={toast.error ? "alert" : "check"}/><span>{toast.text}</span><button aria-label="Dismiss notification" onClick={() => setToasts((items) => items.filter((item) => item.id !== toast.id))}><Icon name="close" style={{width: 14, height: 14}}/></button></div>}</PresenceList></div>
  </div>;
}
