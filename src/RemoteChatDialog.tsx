import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type {
  ConnectionSetupStatus,
  RemoteChatPairing,
  RemoteChatStatus,
} from "./lib/types";
import { copyText } from "./lib/remoteChatTransport";
import { Badge, Button, Modal, Notice, relativeTime } from "./ui";
import "./remote-chat.css";

export function RemoteChatDialog({
  onClose,
  onEnabledChange,
  onNotify,
}: {
  onClose: () => void;
  onEnabledChange: (enabled: boolean) => Promise<RemoteChatStatus>;
  onNotify: (text: string, error?: boolean) => void;
}) {
  const [section, setSection] = useState<"lan" | "tailscale">("lan");
  const [status, setStatus] = useState<RemoteChatStatus | null>(null);
  const [setup, setSetup] = useState<ConnectionSetupStatus | null>(null);
  const [pairing, setPairing] = useState<RemoteChatPairing | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    const poll = async () => {
      try {
        const value = await api.chatRemoteStatus();
        if (live) setStatus(value);
        if (section === "tailscale") {
          const next = await api.connectionSetupStatus();
          if (live) setSetup(next);
        }
      } catch (e) {
        if (live) setError(String(e));
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), 5000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [section]);
  const operation = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const copy = (text: string) =>
    void copyText(text)
      .then(() => onNotify("Copied."))
      .catch((e) => onNotify(String(e), true));
  const remote = section === "tailscale";
  const connected = setup?.tailscaleState === "Running" && !!setup.tailscaleIp;
  const ready =
    !!status?.running &&
    (remote ? !!status.tailscaleEnabled && connected : !!status.enabled);
  const expired =
    pairing && new Date(pairing.expiresAt).getTime() <= Date.now();
  const urls = remote
    ? connected && status
      ? [`http://${setup!.tailscaleIp}:${status.port}/chat/`]
      : []
    : status?.urls || [];
  return (
    <Modal
      title="Chat remotely"
      description="Open your chats in a browser on another device. Keep Llama Deck running on this computer."
      className="remote-chat-dialog"
      onClose={onClose}
    >
      <div className="tabs">
        <button
          className={`tab ${!remote ? "active" : ""}`}
          onClick={() => {
            setSection("lan");
            setPairing(null);
            setError(null);
          }}
        >
          LAN
        </button>
        <button
          className={`tab ${remote ? "active" : ""}`}
          onClick={() => {
            setSection("tailscale");
            setPairing(null);
            setError(null);
          }}
        >
          Remote · Tailscale
        </button>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {!status ? (
        <p className="form-help">Checking chat sharing…</p>
      ) : (
        <>
          {remote ? (
            <section className="remote-chat-setup">
              <p>
                Tailscale connects your devices through an encrypted private
                network. No router changes, domain or certificate setup is
                needed.
              </p>
              <div className="remote-chat-setup-step">
                <span className="step-number">1</span>
                <div>
                  <h3>Connect this computer</h3>
                  <p>
                    {!setup
                      ? "Checking Tailscale…"
                      : !setup.tailscaleInstalled
                        ? "Install Tailscale, then return here. Its installer may ask for administrator permission."
                        : connected
                          ? `Connected · ${setup.tailscaleIp}`
                          : "Sign in to Tailscale. If it is already installed, open it and connect."}
                  </p>
                  <div className="inline-actions">
                    {setup && !setup.tailscaleInstalled ? (
                      <Button
                        small
                        busy={busy}
                        onClick={() =>
                          void operation(async () =>
                            setSetup(await api.installTailscale()),
                          )
                        }
                      >
                        Install Tailscale
                      </Button>
                    ) : setup && !connected ? (
                      <Button
                        small
                        busy={busy}
                        onClick={() =>
                          void operation(async () =>
                            setSetup(await api.tailscaleConnect()),
                          )
                        }
                      >
                        Connect Tailscale
                      </Button>
                    ) : null}
                    <Button
                      small
                      disabled={busy}
                      onClick={() =>
                        void operation(async () =>
                          setSetup(await api.connectionSetupStatus()),
                        )
                      }
                    >
                      Check again
                    </Button>
                  </div>
                  {setup?.tailscaleError && (
                    <p className="form-help">{setup.tailscaleError}</p>
                  )}
                </div>
              </div>
              <div className="remote-chat-setup-step">
                <span className="step-number">2</span>
                <div>
                  <h3>Connect your phone or other device</h3>
                  <p>
                    Install Tailscale on that device, sign in to the same
                    account and connect. Then open the chat link in its browser.
                  </p>
                  <a
                    href="https://tailscale.com/download"
                    target="_blank"
                    rel="noreferrer"
                  >
                    Tailscale for iOS, Android and desktop
                  </a>
                </div>
              </div>
              {!status.tailscaleEnabled ? (
                <Button
                  small
                  variant="primary"
                  disabled={busy || !connected}
                  onClick={() =>
                    void operation(async () => {
                      setStatus(await api.setChatTailscaleEnabled(true));
                    })
                  }
                >
                  Enable remote chat
                </Button>
              ) : (
                <div className="remote-chat-status">
                  <Badge tone={ready ? "success" : ""}>{ready ? "Available through Tailscale" : "Waiting for Tailscale"}</Badge>
                  <Button
                    small
                    busy={busy}
                    onClick={() =>
                      void operation(async () => {
                        setStatus(await api.setChatTailscaleEnabled(false));
                        setPairing(null);
                      })
                    }
                  >
                    Turn off remote access
                  </Button>
                </div>
              )}
            </section>
          ) : (
            <>
              <p>
                Use HTTP on your trusted local network. Pair each browser before
                it can access your chats.
              </p>
              <div className="remote-chat-status">
                <Badge tone={status.enabled && status.running ? "success" : ""}>
                  {status.enabled && status.running
                    ? "Sharing on local network"
                    : "Sharing off"}
                </Badge>
                <Button
                  small
                  busy={busy}
                  onClick={() =>
                    void operation(async () => {
                      setStatus(await onEnabledChange(!status.enabled));
                      setPairing(null);
                    })
                  }
                >
                  {status.enabled
                    ? "Turn off LAN sharing"
                    : "Enable LAN sharing"}
                </Button>
              </div>
            </>
          )}
          {status.error && <Notice tone="error">{status.error}</Notice>}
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
                          setPairing(
                            await api.chatRemotePairing(
                              remote ? "tailscale" : "lan",
                            ),
                          ),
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
          {status.devices.length > 0 && (
            <section className="remote-chat-devices">
              <h3>Paired devices</h3>
              {status.devices.map((device) => (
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
        </>
      )}
    </Modal>
  );
}
