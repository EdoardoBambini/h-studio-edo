import { TailscaleBeforeLoginDialog } from "./TailscaleBeforeLoginDialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./lib/bridge";
import type {
  ConnectionSetupStatus,
  RemoteChatPairing,
  RemoteChatStatus,
} from "./lib/types";
import { migrateTailscaleSshHost } from "./lib/connections";
import { copyText } from "./lib/remoteChatTransport";
import { Badge, Button, Modal, Notice, relativeTime } from "./ui";
import "./remote-chat.css";
type Section = "lan" | "tailscale";
export function RemoteChatDialog({
  onClose,
  onEnabledChange,
  onNotify,
  initialSection = "lan",
  onSectionChange,
}: {
  onClose: () => void;
  onEnabledChange: (
    enabled: boolean,
  ) => Promise<RemoteChatStatus>;
  onNotify: (text: string, error?: boolean) => void;
  initialSection?: Section;
  onSectionChange?: (section: Section) => void;
}) {
  const [section, setSection] = useState<Section>(initialSection);
  const [status, setStatus] = useState<RemoteChatStatus | null>(null);
  const [setup, setSetup] = useState<ConnectionSetupStatus | null>(null);
  const [pairing, setPairing] = useState<RemoteChatPairing | null>(null);
  const [busy, setBusy] = useState(false);
  const [settingUp, setSettingUp] = useState(false);
  const [setupRequested, setSetupRequested] = useState(false);
  const [beforeLogin, setBeforeLogin] = useState(false);
  const [confirmTailscaleBoot, setConfirmTailscaleBoot] = useState(false);
  useEffect(() => { let live = true; void api.getSettings().then(settings => { if (live) setBeforeLogin(settings.runnerBeforeLogin); }).catch(() => {}); return () => { live = false; }; }, []);
  const [error, setError] = useState<string | null>(null);
  const [setupError, setSetupError] = useState<string | null>(null);
  const current = useRef({ section, status, setup, setupRequested });
  current.current = { section, status, setup, setupRequested };
  const alive = useRef(true);
  const epoch = useRef(0);
  const polling = useRef(false);
  const operationPending = useRef(false);
  const setupPending = useRef(false);
  const attemptedState = useRef("");
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      ++epoch.current;
    };
  }, []);
  const refresh = useCallback(async () => {
    if (polling.current) return;
    polling.current = true;
    const revision = epoch.current;
    const tail = current.current.section === "tailscale" || current.current.setupRequested;
    try {
      const valid = () => alive.current && revision === epoch.current;
      const chat = api
        .chatRemoteStatus()
        .then((value) => {
          if (valid()) {
            current.current = { ...current.current, status: value };
            setStatus(value);
          }
        })
        .catch((e) => {
          if (valid() && !current.current.status) setError(String(e));
        });
      const network = tail && !setupPending.current
        ? api.tailscaleSetupStatus().then((value) => {
            if (valid()) { setSetup(value); setSetupError(null); }
          }).catch((e) => {
            if (valid()) setSetupError(String(e));
          })
        : Promise.resolve();
      await Promise.allSettled([chat, network]);
    } finally {
      polling.current = false;
    }
  }, []);
  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        await refresh();
      } catch {
        /* The next poll retries transient status errors. */
      }
      if (live) timer = setTimeout(() => void poll(), 1500);
    };
    const focus = () => void refresh().catch(() => {});
    const visibility = () => {
      if (document.visibilityState === "visible") focus();
    };
    void poll();
    window.addEventListener("focus", focus);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      live = false;
      clearTimeout(timer);
      window.removeEventListener("focus", focus);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [section, refresh]);
  const startSetup = useCallback(
    async (force = false) => {
      if (setupPending.current) return;
      const now = current.current;
      if (!now.status?.tailscaleEnabled) return;
      const state = now.setup
        ? `${now.setup.tailscaleInstalled}:${now.setup.tailscaleState}`
        : "initial";
      if (!force && attemptedState.current === state) return;
      attemptedState.current = state;
      setupPending.current = true;
      setSettingUp(true);
      setError(null);
      ++epoch.current;
      try {
        const next = await api.setupTailscale();
        migrateTailscaleSshHost(now.setup?.tailscaleIp, next.tailscaleIp);
        if (alive.current) {
          attemptedState.current = `${next.tailscaleInstalled}:${next.tailscaleState}`;
          setSetup(next);
        }
      } catch (e) {
        if (alive.current) { setError(String(e)); setSetupRequested(false); }
      } finally {
        setupPending.current = false;
        if (alive.current) {
          setSettingUp(false);
          ++epoch.current;
          void refresh();
        }
      }
    },
    [refresh],
  );
  const remote = section === "tailscale";
  const enabled =
    !!status && (status.enabled || status.tailscaleEnabled);
  const connected = setup?.tailscaleState === "Running" && !!setup.tailscaleIp;
  const startupReady = !beforeLogin || setup?.tailscaleBeforeLogin !== false;
  const setupComplete = connected && startupReady;
  const ready = enabled && !!status?.running && (!remote || connected);
  useEffect(() => {
    if (setupComplete || !enabled) setSetupRequested(false);
  }, [setupComplete, enabled]);
  useEffect(() => {
    if (setupRequested && enabled && setup && !setupComplete && !settingUp)
      void startSetup();
  }, [
    setupRequested,
    enabled,
    setup?.tailscaleInstalled,
    setup?.tailscaleState,
    setupComplete,
    settingUp,
    startSetup,
  ]);
  const operation = async (work: () => Promise<void>) => {
    if (operationPending.current) return;
    operationPending.current = true;
    setBusy(true);
    setError(null);
    ++epoch.current;
    try {
      await work();
    } catch (e) {
      if (alive.current) {
        if (
          current.current.status &&
          (current.current.section === "lan"
            ? current.current.status.enabled
            : current.current.status.tailscaleEnabled)
        )
          setError(String(e));
        else onNotify(String(e), true);
      }
    } finally {
      operationPending.current = false;
      if (alive.current) {
        setBusy(false);
        ++epoch.current;
        void refresh();
      }
    }
  };
  const enable = () =>
    void operation(async () => {
      const value = await onEnabledChange(true);
      if (!alive.current) return;
      setStatus(value);
      current.current = { ...current.current, status: value };
    });
  const copy = (text: string) =>
    void copyText(text)
      .then(() => onNotify("Copied."))
      .catch((e) => onNotify(String(e), true));
  const select = (value: Section) => {
    ++epoch.current;
    current.current = { ...current.current, section: value };
    setSection(value);
    onSectionChange?.(value);
    setPairing(null);
    setError(null);
  };
  const pairingAddress = remote ? setup?.tailscaleIp : status?.urls[0];
  useEffect(() => setPairing(null), [section, pairingAddress, status?.port]);
  const expired =
    pairing && new Date(pairing.expiresAt).getTime() <= Date.now();
  const urls = remote
    ? connected && status
      ? [`http://${setup!.tailscaleIp}:${status.port}/chat/`]
      : []
    : status?.urls || [];
  const devices =
    status?.devices.filter(
      (device) => (device.transport || "lan") === section,
    ) || [];
  if (confirmTailscaleBoot) return <TailscaleBeforeLoginDialog onClose={() => setConfirmTailscaleBoot(false)}
    onContinue={() => { setConfirmTailscaleBoot(false); setSetupRequested(true); void startSetup(true); }}/>;
  return (
    <Modal
      title="Chat remotely"
      className="remote-chat-dialog"
      onClose={onClose}
    >
      {enabled && <div className="tabs remote-chat-tabs">
        <button
          className={`tab ${!remote ? "active" : ""}`}
          onClick={() => select("lan")}
        >
          LAN
        </button>
        <button
          className={`tab ${remote ? "active" : ""}`}
          onClick={() => select("tailscale")}
        >
          Remote · Tailscale
        </button>
      </div>}
      {!status ? (
        error ? (
          <Notice tone="error">
            {error}
            <Button small onClick={() => void refresh()}>
              Retry
            </Button>
          </Notice>
        ) : (
          <p className="form-help">Checking chat sharing…</p>
        )
      ) : !enabled ? (
        <div className="remote-chat-enable">
          <Button variant="primary" icon="globe" busy={busy} onClick={enable}>
            Enable remote chat
          </Button>
        </div>
      ) : (
        <div className="remote-chat-content">
          {error && (
            <Notice tone="error">
              {error}
              {remote && (
                <Button
                  small
                  disabled={settingUp}
                  onClick={() => { if (setup?.platform === "macos" && !startupReady) setConfirmTailscaleBoot(true); else { setSetupRequested(true); void startSetup(true); } }}
                >
                  Retry setup
                </Button>
              )}
            </Notice>
          )}
          {remote && setupError && <Notice tone="error">{setupError}</Notice>}
          {status.error && <Notice tone="error">{status.error}</Notice>}
          <div className="remote-chat-status">
            <Badge tone={ready ? "success" : ""}>
              {ready
                ? remote
                  ? "Available through Tailscale"
                  : "Sharing on local network"
                : remote
                  ? !setup
                    ? setupError ? "Tailscale status unavailable" : "Checking Tailscale…"
                    : settingUp || setupRequested
                      ? !setup.tailscaleInstalled
                        ? "Installing Tailscale…"
                        : "Waiting for Tailscale login…"
                      : !setup.tailscaleInstalled
                        ? "Tailscale is not installed"
                        : "Tailscale is not connected"
                  : "Starting chat sharing…"}
            </Badge>
          </div>
          {remote && setup && connected && !startupReady && <p className="form-help">{setup.platform === "macos" ? "Set up the included system component to keep Tailscale available before login." : "Tailscale needs unattended access to work before login."}</p>}
          {remote && setup && (!connected || !startupReady) && !error && (
            <div className="inline-actions">
              <Button small busy={settingUp} disabled={settingUp}
                onClick={() => { if (setup?.platform === "macos" && !startupReady) setConfirmTailscaleBoot(true); else { setSetupRequested(true); void startSetup(true); } }}>
                {connected ? "Enable access before login" : setup.tailscaleInstalled ? "Connect Tailscale" : "Install and connect Tailscale"}
              </Button>
            </div>
          )}
          {remote ? (
            <p>
              Install Tailscale on your phone or other device, sign in to the
              same account and connect to the Tailscale VPN. Then open the chat
              link in the browser.{" "}
              <a
                href="https://tailscale.com/download"
                target="_blank"
                rel="noreferrer"
              >
                Get Tailscale
              </a>
            </p>
          ) : (
            <p>
              Open the link on a device connected to this local network. Keep
              Llama Deck running on this computer.
            </p>
          )}
          {ready && (
            <>
              <div className="remote-chat-addresses">
                {urls.map((url) => (
                  <div className="remote-chat-address" key={url}>
                    <div>
                      <span>
                        {url.includes("127.0.0.1")
                          ? "On this computer"
                          : remote
                            ? "On your Tailscale devices"
                            : "On your local network"}
                      </span>
                      <code>{url}</code>
                    </div>
                    <Button
                      small
                      icon="copy"
                      ariaLabel="Copy chat address"
                      onClick={() => copy(url)}
                    />
                  </div>
                ))}
              </div>
              <div className="remote-chat-pairing">
                {pairing && !expired ? (
                  <>
                    <img
                      alt="Scan to pair this browser"
                      width="168"
                      height="168"
                      src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(pairing.qrSvg)}`}
                    />
                    <div>
                      <h3>Pair a device</h3>
                      <p>Scan the code, or open the link and enter:</p>
                      <strong className="remote-chat-code">
                        {pairing.code}
                      </strong>
                      <small>
                        Expires at{" "}
                        {new Date(pairing.expiresAt).toLocaleTimeString([], {
                          hour: "2-digit",
                          minute: "2-digit",
                        })}
                      </small>
                      <Button
                        small
                        icon="copy"
                        onClick={() => copy(pairing.url)}
                      >
                        Copy pairing link
                      </Button>
                    </div>
                  </>
                ) : (
                  <div>
                    <h3>
                      {expired ? "Pairing code expired" : "Pair a device"}
                    </h3>
                    <p>
                      The browser uses the permissions selected in each chat.
                    </p>
                    <Button
                      small
                      icon="plus"
                      busy={busy}
                      onClick={() =>
                        void operation(async () =>
                          setPairing(await api.chatRemotePairing(section)),
                        )
                      }
                    >
                      Create pairing code
                    </Button>
                  </div>
                )}
              </div>
            </>
          )}
          {devices.length > 0 && (
            <section className="remote-chat-devices">
              <h3>Paired devices</h3>
              {devices.map((device) => (
                <div className="remote-chat-device" key={device.id}>
                  <div>
                    <span>{device.label || "Browser"}</span>
                    <small>Last used {relativeTime(device.lastSeenAt)}</small>
                  </div>
                  <Button
                    small
                    disabled={busy}
                    onClick={() =>
                      void operation(async () =>
                        setStatus(await api.chatRemoteRevoke(device.id)),
                      )
                    }
                  >
                    Revoke
                  </Button>
                </div>
              ))}
            </section>
          )}
        </div>
      )}
    </Modal>
  );
}
