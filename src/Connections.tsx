import { useEffect, useState, type ReactNode } from "react";
import type {
  Settings,
  ScannedModel,
  RemoteAccessStatus,
  LanAccessStatus,
  RemoteHealthCheck,
} from "./lib/types";
import {
  connectionAddresses,
  isVpnAddress,
  listenerCoversAddress,
  networkEndpoint,
  lanEndpoint,
  connectionConfig,
  connectionHealthChecks,
  connectionHealthPassed,
  profileContext,
  sshTunnelCommand,
  type ConnectionMode,
  type NetworkRoute,
} from "./lib/connections";
import { Icon } from "./icons";
import { Disclosure } from "./Disclosure";
import { reportFieldError } from "./FieldErrors";

class ConnectionFieldError extends Error {
  constructor(readonly field: string, message: string) { super(message); }
}
function validateHost(field: string, host: string, port: number, publicAddress = false) {
  try { networkEndpoint(host, port); } catch { throw new ConnectionFieldError(field, "Enter a hostname or IP without a scheme, port or path."); }
  if (publicAddress && isLocalHost(host)) throw new ConnectionFieldError(field, "Use your router’s public IP or a domain pointing to it. For a private address, choose LAN or Private VPN.");
}
function checkHost(field: string, host: string, port: number, publicAddress = false) {
  if (!host.trim()) return;
  try { validateHost(field, host.trim(), port, publicAddress); } catch (error) { if (error instanceof ConnectionFieldError) reportFieldError(error.field, error.message); }
}
import {
  Badge,
  Button,
  Empty,
  PageHeading,
  Panel,
  Select,
  ControlHint,
  Switch,
  Modal,
} from "./ui";
import "./connections.css";

type Harness = "opencode" | "pi" | "other" | "curl";
type ClientOs = "mac" | "windows" | "linux";
const isLocalHost = (value: string) => {
  const host = value.toLowerCase().replace(/^\[|\]$/g, "");
  return !!connectionAddresses([host]).length || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host === "0.0.0.0" || host.startsWith("127.") || host === "::" || host === "::1" || /^(fc|fd|fe[89ab])[0-9a-f:]*:/i.test(host);
};
const origin = (host: string, port: number) =>
  `https://${
    host.includes(":") && !host.startsWith("[") ? `[${host}]` : host
  }:${port}`;

export function Connections({
  settings,
  library = [],
  remoteStatus,
  lanStatus,
  health,
  hostname,
  serverAddresses = [],
  serverUsername,
  preferredAddress,
  native = true,
  busySaving = false,
  runnerRunning = false,
  onSaveRemote,
  onSaveLocalPort,
  onSaveConnection,
  onRevealKey,
  onRotateKey,
  onCopy,
  onOpenLibrary,
  onCheckAccess,
  onExportCa,
  checkingAccess = false,
  onError,
}: {
  settings: Settings;
  library?: ScannedModel[];
  remoteStatus: RemoteAccessStatus | null;
  health?: RemoteHealthCheck;
  lanStatus?: LanAccessStatus | null;
  hostname?: string;
  serverAddresses?: string[];
  serverUsername?: string;
  preferredAddress?: string;
  native?: boolean;
  busySaving?: boolean;
  runnerRunning?: boolean;
  onSaveRemote?: (remote: Settings["remoteAccess"]) => Promise<void>;
  onSaveLocalPort?: (port: number) => Promise<void>;
  onSaveConnection?: (
    patch: Partial<Pick<Settings, "apiPort" | "remoteAccess" | "lanAccess">>
  ) => Promise<void>;
  onRevealKey?: () => Promise<string>;
  onRotateKey?: () => Promise<string>;
  onCopy: (text: string) => void;
  onOpenLibrary: () => void;
  onCheckAccess?: () => void;
  onExportCa?: () => void;
  checkingAccess?: boolean;
  onError?: (message: string) => void;
}) {
  const [mode, setMode] = useState<ConnectionMode>("local");
  const [route, setRoute] = useState<NetworkRoute>("lan");
  const [harness, setHarness] = useState<Harness>("opencode");
  const [exampleAlias, setExampleAlias] = useState("");
  const [clientOs, setClientOs] = useState<ClientOs>("mac");
  const [operation, setOperation] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [rotateConfirm, setRotateConfirm] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  const [publicHost, setPublicHost] = useState(settings.remoteAccess.advertisedHost);
  useEffect(() => setPublicHost(settings.remoteAccess.advertisedHost), [settings.remoteAccess.advertisedHost]);
  const [preferences, setPreferences] = useState(readConnectionPreferences);
  const updatePreference = (key: keyof ConnectionPreferences, value: string) =>
    setPreferences((previous) => ({ ...previous, [key]: value }));
  useEffect(() => {
    try {
      localStorage.setItem(
        "llama-deck.connections.v1",
        JSON.stringify(preferences)
      );
    } catch {
      /* Optional non-secret client convenience. */
    }
  }, [preferences]);
  const addresses = connectionAddresses(serverAddresses);
  const lanAddresses = addresses.filter((address) => !isVpnAddress(address));
  const vpnAddresses = addresses.filter(isVpnAddress);
  const localHostname = hostname
    ? hostname.replace(/\.local$/i, "") + ".local"
    : "";
  const selectedLan =
    lanStatus?.running && lanStatus.url
      ? new URL(lanStatus.url).hostname
      : preferredAddress && lanAddresses.includes(preferredAddress)
      ? preferredAddress
      : lanAddresses[0] || "";
  const remoteUrl =
    remoteStatus?.url ||
    (settings.remoteAccess.advertisedHost
      ? origin(settings.remoteAccess.advertisedHost, settings.remoteAccess.port)
      : null);
  const advertisedHost = remoteUrl
    ? new URL(remoteUrl).hostname.replace(/^\[|\]$/g, "")
    : settings.remoteAccess.advertisedHost;
  const remotePort = remoteStatus?.running
    ? remoteStatus.port ?? settings.remoteAccess.port
    : settings.remoteAccess.port;
  const networkHost =
    route === "lan"
      ? selectedLan
      : route === "vpn"
      ? preferences.vpnHost.trim() || vpnAddresses[0] || ""
      : advertisedHost;
  const network = mode === "direct";
  const lan = network && route === "lan";
  const secure = network && !lan;
  const accessEnabled = lan
    ? settings.lanAccess.enabled
    : settings.remoteAccess.enabled;
  const managedCa = remoteStatus?.running
    ? !!remoteStatus.caCertificate
    : !settings.remoteAccess.certificatePath;
  const secureHostCandidate = route === "public"
    ? publicHost.trim()
    : preferences.vpnHost.trim() || vpnAddresses[0] || settings.remoteAccess.advertisedHost || selectedLan || localHostname;
  let targetUrl: string | null = null;
  let targetError = "";
  if (lan) {
    try {
      const liveHost =
        lanStatus?.running && lanStatus.url
          ? new URL(lanStatus.url).hostname
          : selectedLan;
      targetUrl = lanEndpoint(
        `http://${liveHost}:${settings.lanAccess.port}/v1`
      );
    } catch (error) {
      targetError = error instanceof Error ? error.message : String(error);
    }
    if (lanStatus?.error) targetError = lanStatus.error;
  }
  if (secure) {
    if (!networkHost)
      targetError =
        route === "lan"
          ? "No LAN address was detected. Check the provider’s network connection, or use SSH with a known hostname."
          : route === "public"
          ? "Enter and save the provider’s public IP or domain."
          : "Enter the provider’s VPN address or hostname.";
    else {
      try {
        targetUrl = networkEndpoint(networkHost, remotePort);
      } catch (error) {
        targetError =
          error instanceof Error
            ? error.message
            : "Enter a valid client address.";
      }
    }
    if (route === "public" && networkHost && isLocalHost(networkHost))
      targetError = "This is a private address. Enter your router’s public IP or a domain pointing to it, or choose LAN / Private VPN.";
    if (
      !targetError && remoteStatus?.running &&
      !listenerCoversAddress(
        networkHost,
        remoteStatus?.coveredAddresses,
        remoteStatus?.bindAddress ?? undefined
      )
    ) {
      targetError = !remoteStatus?.coveredAddresses
        ? "This provider has not reported certificate coverage. Restart it using the current app to verify this address."
        : !remoteStatus.coveredAddresses.some(
            (host) => host.toLowerCase() === networkHost.toLowerCase()
          )
        ? managedCa
          ? "Restart the provider to include this detected address in its managed certificate. The trusted CA stays the same."
          : "The running custom certificate does not cover this address. Use its configured hostname with local DNS, or supply a certificate that includes this IP."
        : "The HTTPS listener is bound to a different interface. In Advanced connection options, select this interface or 0.0.0.0, then restart the provider.";
    }
  }
  const sshHost = preferences.sshHost.trim() || selectedLan || localHostname;
  const sshUser = preferences.sshUser.trim() || serverUsername || "";
  const sshTarget = sshUser && sshHost ? `${sshUser}@${sshHost}` : "";
  const localPort = Number(preferences.localPort || "18082");
  let sshCommand = "";
  let sshError = "";
  try {
    if (!sshTarget)
      throw new Error("Enter the SSH username and the provider’s address.");
    if (
      /[\s@]/.test(sshHost) ||
      /[\s@]/.test(sshUser) ||
      sshHost.startsWith("-") ||
      sshUser.startsWith("-")
    )
      throw new Error(
        "Enter a username and host separately, without spaces or SSH options."
      );
    sshCommand = sshTunnelCommand(settings.apiPort, sshTarget, {
      localPort,
      sshPort: Number(preferences.sshPort || "22"),
      identityFile: preferences.identityFile,
      shell: clientOs === "windows" ? "powershell" : "posix",
    });
  } catch (error) {
    sshError = error instanceof Error ? error.message : "Check the SSH fields.";
  }
  const connectionError = network
    ? targetError
    : mode === "ssh"
    ? sshError
    : "";
  const connectionReady = !connectionError;
  // Hidden fallback values only keep catalog generation independent of incomplete setup.
  // Client fields and exports remain unavailable until the chosen route is verified.
  const config = connectionConfig(
    settings.apiPort,
    settings.modelProfiles,
    settings.contextSize,
    lan ? "lan" : mode,
    lan ? targetUrl || "http://192.168.1.1:8083/v1" : targetUrl || remoteUrl,
    null,
    library,
    Number.isInteger(localPort) && localPort > 0 && localPort <= 65535
      ? localPort
      : 18082
  );
  const profiles = config.profiles;
  const selected =
    profiles.find((profile) => profile.apiAlias === exampleAlias) ||
    profiles[0];
  const alias = selected?.apiAlias || "";
  const perform = async (name: string, action: () => Promise<void>) => {
    setOperation(name);
    try {
      await action();
    } catch (error) {
      if (error instanceof ConnectionFieldError) reportFieldError(error.field, error.message);
      else onError?.(error instanceof Error ? error.message : String(error));
    } finally {
      setOperation("");
    }
  };
  const toggleSecure = () =>
    void perform("secure", async () => {
      if (!onSaveRemote) return;
      const host = secureHostCandidate;
      if (!settings.remoteAccess.enabled) validateHost(route === "public" ? "public-host" : "vpn-host", host, settings.remoteAccess.port || 8443, route === "public");
      await onSaveRemote({
        ...settings.remoteAccess,
        enabled: !settings.remoteAccess.enabled,
        advertisedHost:
          host,
        bindAddress: settings.remoteAccess.bindAddress || "0.0.0.0",
        port: settings.remoteAccess.port || 8443,
      });
      setApiKey("");
    });
  const contextFor = (profile: typeof profiles[number]) =>
    profileContext(profile, settings.contextSize, library);
  const keyHelp = network
    ? "Paste the API key copied above."
    : "Enter local if a key is required. The endpoint stays on this computer; SSH authenticates the encrypted tunnel separately.";
  const selectedFields = (
    <>
      <CopyField label="Model ID" value={alias} onCopy={onCopy} />
      <CopyField
        label="Display name"
        value={selected?.name || alias}
        onCopy={onCopy}
      />
    </>
  );

  return (
    <>
      <PageHeading
        title="Connect"
        description="Connect another app to your API profiles."
      />
      <div className="connections-layout">
        <div className="stack">
          <Panel title="Connect an app" icon="plug">
            <div className="panel-body">
              <div
                className="connection-choice-grid"
                role="group"
                aria-label="Connection method"
              >
                {(
                  [
                    ["local", "This computer", "Local endpoint"],
                    ["lan", "LAN", "HTTP · same network"],
                    ["vpn", "Private VPN", "Remote · private network"],
                    ["public", "Public internet", "Remote · router setup"],
                    ["ssh", "SSH tunnel", "Encrypted forwarding"],
                  ] as const
                ).map(([id, label, description]) => {
                  const selected =
                    id === "local" || id === "ssh"
                      ? mode === id
                      : mode === "direct" && route === id;
                  return (
                    <button
                      key={id}
                      className={`connection-choice ${
                        selected ? "selected" : ""
                      }`}
                      aria-pressed={selected}
                      onClick={() => {
                        if (id === "local" || id === "ssh") setMode(id);
                        else {
                          setMode("direct");
                          setRoute(id);
                        }
                      }}
                    >
                      <strong>{label}</strong>
                      <span>{description}</span>
                    </button>
                  );
                })}
              </div>
              {mode === "local" && (
                <p className="form-help">
                  Use this endpoint for an app running on the same computer as
                  Llama Deck.
                </p>
              )}
              {network && (
                <>
                  <div className="connection-access-control">
                    <div>
                      <strong>
                        {lan
                          ? "Allow LAN connections"
                          : "Allow HTTPS connections"}
                      </strong>
                      <p>
                        {lan
                          ? "Share inference on this network over HTTP with an API key. Traffic is unencrypted; use a trusted network."
                          : "Encrypted inference with an API key. Enable this once for VPN and public HTTPS connections."}
                      </p>
                    </div>
                    <Switch
                      label={
                        lan
                          ? "Allow LAN connections"
                          : "Allow HTTPS connections"
                      }
                      checked={accessEnabled}
                      onChange={
                        lan
                          ? () =>
                              void perform("lan", async () => {
                                if (onSaveConnection)
                                  await onSaveConnection({
                                    lanAccess: {
                                      ...settings.lanAccess,
                                      enabled: !settings.lanAccess.enabled,
                                      bindAddress: "0.0.0.0",
                                    },
                                  });
                              })
                          : toggleSecure
                      }
                      disabled={
                        !native ||
                        busySaving ||
                        !!operation ||
                        (lan ? !onSaveConnection : !onSaveRemote) ||
                        (!lan &&
                          !settings.remoteAccess.enabled &&
                          !secureHostCandidate)
                      }
                      disabledReason={
                        !native
                          ? "Open the desktop app to change connection settings."
                          : busySaving || operation
                          ? "A connection change is in progress."
                          : "A provider address must be available before enabling secure access."
                      }
                    />
                  </div>
                  {!lan && (
                    <div className="connection-address-card">
                      {route === "vpn" ? (
                        <>
                          <div className="connection-address-heading">
                            <strong>Provider’s private VPN address</strong>
                          </div>
                          <div className="form-field">
                            <label htmlFor="vpn-host">VPN hostname or IP</label>
                            <input
                              id="vpn-host"
                              className="text-input"
                              value={preferences.vpnHost}
                              onBlur={() => checkHost("vpn-host", preferences.vpnHost, remotePort)}
                              placeholder={
                                vpnAddresses[0] ||
                                "Enter the address shown by your VPN"
                              }
                              onChange={(event) =>
                                updatePreference("vpnHost", event.target.value)
                              }
                            />
                          </div>
                          <p className="form-help">
                            Connect the provider and client to the same private
                            VPN. Enter the address assigned to the provider by
                            your VPN. The connection uses HTTPS and an API key.
                          </p>
                          <Disclosure className="connection-details" summary="Set up a private VPN">
                            <p className="form-help">
                              <a
                                href="https://tailscale.com/kb/1017/install"
                                target="_blank"
                                rel="noreferrer"
                              >
                                Tailscale
                              </a>{" "}
                              offers guided setup.{" "}
                              <a
                                href="https://www.wireguard.com/quickstart/"
                                target="_blank"
                                rel="noreferrer"
                              >
                                WireGuard
                              </a>{" "}
                              or{" "}
                              <a
                                href="https://headscale.net/stable/"
                                target="_blank"
                                rel="noreferrer"
                              >
                                Headscale
                              </a>{" "}
                              support infrastructure you manage. Llama Deck does
                              not install the VPN or change your router. If you
                              use a VPN DNS name, add it in Advanced connection
                              options so the certificate covers it.
                            </p>
                          </Disclosure>
                        </>
                      ) : (
                        <>
                          <div className="connection-address-heading">
                            <strong>Public address</strong>
                          </div>
                          <div className="connection-address-input">
                            <div className="form-field">
                              <label htmlFor="public-host">Public IP or domain</label>
                              <input id="public-host" className="text-input" value={publicHost}
                                onBlur={() => checkHost("public-host", publicHost, remotePort, true)}
                                placeholder="203.0.113.10 or provider.example.net"
                                onChange={(event) => setPublicHost(event.target.value)} />
                            </div>
                            <Button small busy={operation === "public-address"}
                              disabled={!native || busySaving || !!operation || !onSaveRemote || publicHost.trim() === settings.remoteAccess.advertisedHost}
                              onClick={() => void perform("public-address", async () => {
                                validateHost("public-host", publicHost.trim(), settings.remoteAccess.port, true);
                                await onSaveRemote?.({...settings.remoteAccess, advertisedHost: publicHost.trim()});
                              })}>Save address</Button>
                          </div>
                          <p className="form-help">
                            A reachable public IP works without a domain. A domain or dynamic DNS name is more convenient if your router’s IP changes.
                          </p>
                          <Disclosure className="connection-details" summary="Router and public access setup">
                            <ol className="connection-public-steps">
                              <li>Find the internet/WAN address in your router. If your ISP uses CGNAT, request a public IP or use a private VPN instead.</li>
                              <li>Reserve this computer’s LAN address{selectedLan ? <> (<code>{selectedLan}</code>)</> : ""}. Forward TCP port <code>{remotePort}</code> on the router to port <code>{remotePort}</code> on this computer. Allow that port in the computer’s firewall.</li>
                              <li>Enter the public IP above, or a domain that points to it. For a changing public IP, configure dynamic DNS on your router or computer.</li>
                              <li>Complete certificate trust below, then test from a different network, such as a phone’s mobile connection. A check on this computer cannot verify your router’s forwarding.</li>
                            </ol>
                            <p className="form-help">Forward only the HTTPS port. Keep the LAN HTTP and local provider ports private. A VPN avoids public port forwarding and usually works behind CGNAT.</p>
                          </Disclosure>
                        </>
                      )}
                    </div>
                  )}
                  <div className="connection-security-state">
                    <Icon name={lan ? "plug" : "shield"} />
                    <span>
                      {lan
                        ? "HTTP · LAN only · API key required"
                        : "HTTPS · API key required"}
                    </span>
                    <Badge
                      tone={
                        (lan ? lanStatus?.running : remoteStatus?.running)
                          ? "success"
                          : "neutral"
                      }
                    >
                      {(lan ? lanStatus?.running : remoteStatus?.running)
                        ? "Sharing active"
                        : accessEnabled ? "Starts with provider" : "Sharing off"}
                    </Badge>
                  </div>
                  {lan && (
                    <p className="form-help">
                      Keep the LAN HTTP port out of router port-forwarding
                      rules.
                    </p>
                  )}
                  {secure && (
                    <Disclosure key={route} className="connection-details" summary="Certificate and connection check" defaultOpen={accessEnabled && !connectionReady}>
                      <div className="step-list connection-setup-steps">
                        <Step n={1} title="Verify HTTPS">
                          Start the provider with HTTPS enabled. The check
                          verifies the listener, certificate and API key. The
                          certificate must cover the VPN or public address
                          selected above.
                          <div className="inline-actions connection-actions">
                            <Button
                              small
                              icon="settings"
                              onClick={() => setAdvanced(true)}
                            >
                              Advanced connection options
                            </Button>
                            {onCheckAccess && (
                              <Button
                                small
                                icon="refresh"
                                busy={checkingAccess}
                                disabled={!remoteStatus?.running}
                                disabledReason="Start the provider with secure access enabled first."
                                onClick={onCheckAccess}
                              >
                                Check listener
                              </Button>
                            )}
                          </div>
                          {remoteStatus?.running &&
                            health &&
                            !checkingAccess && (
                              <ConnectionHealth health={health} />
                            )}
                          {remoteStatus?.running &&
                            advertisedHost &&
                            networkHost !== advertisedHost && (
                              <p className="form-help">
                                Configured certificate address:{" "}
                                <code>{advertisedHost}</code>. This route uses{" "}
                                <code>
                                  {networkHost || "an address you select above"}
                                </code>
                                . A listener check verifies the configured
                                address; the real client must test the selected
                                route.
                              </p>
                            )}
                        </Step>
                        <Step
                          n={2}
                          title={
                            managedCa
                              ? "Trust the certificate once on the client"
                              : "Check the certificate on the client"
                          }
                        >
                          {managedCa ? (
                            <>
                              Export this installation’s public CA certificate,
                              transfer it to the client over a trusted channel,
                              and save it as <code>llama-deck-ca.crt</code>.
                              Your client must trust this CA as well as send the API key.
                              <div className="inline-actions connection-actions">
                                {onExportCa && (
                                  <Button
                                    small
                                    icon="download"
                                    disabled={!remoteStatus?.caCertificate}
                                    disabledReason="Start secure access to generate its public CA."
                                    onClick={onExportCa}
                                  >
                                    Export public CA certificate
                                  </Button>
                                )}
                                <Button
                                  small
                                  icon="copy"
                                  disabled={!remoteStatus?.caCertificate}
                                  disabledReason="Start secure access to generate its public CA."
                                  onClick={() =>
                                    remoteStatus?.caCertificate &&
                                    onCopy(remoteStatus.caCertificate)
                                  }
                                >
                                  Copy public CA
                                </Button>
                              </div>
                              <TrustGuide
                                os={clientOs}
                                setOs={setClientOs}
                                onCopy={onCopy}
                              />
                              {route === "public" && <p className="form-help">
                                This works with either a public IP or a domain. To avoid importing a CA on each client, use a publicly trusted certificate in Advanced connection options. The app does not obtain or renew public certificates.
                              </p>}
                            </>
                          ) : (
                            <>
                              A publicly trusted certificate needs no import.
                              For a private CA, import the issuer into the
                              client’s trust store and runtime. The URL must use
                              a name or IP included in the running certificate.
                            </>
                          )}
                        </Step>
                      </div>
                    </Disclosure>
                  )}
                </>
              )}
              {mode === "ssh" && (
                <div className="step-list connection-setup-steps">
                  <Step n={1} title="Choose the provider’s SSH login">
                    Run this command on the client computer. SSH must already be
                    enabled on the provider. The detected address and signed-in
                    desktop account are filled in when available; edit them if
                    your SSH login differs.
                    <div className="connection-form-grid connection-actions">
                      <div className="form-field">
                        <label htmlFor="ssh-host">Provider address</label>
                        <input
                          id="ssh-host"
                          className="text-input"
                          value={sshHost}
                          onBlur={() => checkHost("ssh-host", sshHost, 22)}
                          placeholder="Provider IP or hostname"
                          onChange={(event) =>
                            updatePreference("sshHost", event.target.value)
                          }
                        />
                      </div>
                      <div className="form-field">
                        <label htmlFor="ssh-user">SSH username</label>
                        <input
                          id="ssh-user"
                          className="text-input"
                          value={sshUser}
                          onBlur={() => { if (/[\s@]/.test(sshUser) || sshUser.startsWith("-")) reportFieldError("ssh-user", "Enter the SSH username without spaces or SSH options."); }}
                          placeholder="Your account on the provider"
                          onChange={(event) =>
                            updatePreference("sshUser", event.target.value)
                          }
                        />
                      </div>
                    </div>
                    <Disclosure className="connection-details" summary="Ports and optional key file">
                      <div className="connection-form-grid connection-actions">
                        <div className="form-field">
                          <label htmlFor="ssh-local-port">
                            Client tunnel port
                          </label>
                          <input
                            id="ssh-local-port" type="number" min={1} max={65535} step={1}
                            className="text-input"
                            inputMode="numeric"
                            value={preferences.localPort}
                            placeholder="18082"
                            onChange={(event) =>
                              updatePreference("localPort", event.target.value)
                            }
                          />
                          <p className="form-help">
                            Changes the client URL below too.
                          </p>
                        </div>
                        <div className="form-field">
                          <label htmlFor="ssh-port">SSH server port</label>
                          <input
                            id="ssh-port" type="number" min={1} max={65535} step={1}
                            className="text-input"
                            inputMode="numeric"
                            value={preferences.sshPort}
                            placeholder="22"
                            onChange={(event) =>
                              updatePreference("sshPort", event.target.value)
                            }
                          />
                        </div>
                        <div className="form-field connection-full-width">
                          <label htmlFor="ssh-key">
                            Private key path on the client · optional
                          </label>
                          <input
                            id="ssh-key"
                            className="text-input"
                            value={preferences.identityFile}
                            placeholder="~/.ssh/id_ed25519"
                            onChange={(event) =>
                              updatePreference(
                                "identityFile",
                                event.target.value
                              )
                            }
                          />
                          <p className="form-help">
                            Private-key file on the client. Leave blank to use
                            your SSH agent or normal authentication.
                          </p>
                        </div>
                      </div>
                    </Disclosure>
                  </Step>
                  <Step
                    n={2}
                    title="Copy the complete command to the client terminal"
                  >
                    <div
                      className="tabs connection-client-tabs"
                      aria-label="SSH command shell"
                    >
                      <button
                        className={`tab ${
                          clientOs !== "windows" ? "active" : ""
                        }`}
                        onClick={() => setClientOs("mac")}
                      >
                        macOS / Linux
                      </button>
                      <button
                        className={`tab ${
                          clientOs === "windows" ? "active" : ""
                        }`}
                        onClick={() => setClientOs("windows")}
                      >
                        Windows PowerShell
                      </button>
                    </div>
                    {sshCommand ? (
                      <Code text={sshCommand} onCopy={onCopy} />
                    ) : (
                      <p className="form-help">Enter the SSH login to generate its command.</p>
                    )}
                    Verify the provider’s host-key fingerprint before accepting a
                    first connection. Leave the terminal open; stop the tunnel
                    with Ctrl+C. From outside the LAN, use an SSH address
                    reachable through your VPN or existing remote SSH setup.
                  </Step>
                  <Step n={3} title="Configure the client with the tunnel running">
                    The client connects to its own loopback address. SSH
                    encrypts the connection to the provider. HTTPS sharing can
                    remain off for this route; no HTTPS port needs to be
                    exposed.
                  </Step>
                </div>
              )}
              <div className="connection-client-setup">
              {network && (
                  <div className="connection-credentials">
                    <div className="connection-step-body">
                      <div className="inline-actions connection-actions">
                        <Button
                          small
                          icon="copy"
                          busy={operation === "copy-key"}
                          disabled={
                            !native ||
                            !accessEnabled ||
                            !onRevealKey ||
                            !!operation ||
                            busySaving
                          }
                          disabledReason="Enable this connection first."
                          onClick={() =>
                            void perform("copy-key", async () => {
                              if (onRevealKey) onCopy(await onRevealKey());
                            })
                          }
                        >
                          Copy API key
                        </Button>
                      </div>
                      {apiKey && (
                        <div className="connection-key">
                          <CopyField
                            label="API key · keep private"
                            value={apiKey}
                            onCopy={onCopy}
                          />
                        </div>
                      )}
                      <Disclosure className="connection-key-options" summary="Manage API key"><div className="inline-actions">                        <Button
                          small
                          busy={operation === "reveal-key"}
                          disabled={
                            !native ||
                            !accessEnabled ||
                            !onRevealKey ||
                            !!operation ||
                            busySaving
                          }
                          disabledReason="Enable this connection first."
                          onClick={() =>
                            apiKey
                              ? setApiKey("")
                              : void perform("reveal-key", async () => {
                                  if (onRevealKey)
                                    setApiKey(await onRevealKey());
                                })
                          }
                        >
                          {apiKey ? "Hide key" : "Reveal key"}
                        </Button>
                        <Button
                          small
                          disabled={
                            !native ||
                            !accessEnabled ||
                            !onRotateKey ||
                            !!operation ||
                            busySaving
                          }
                          disabledReason="Enable this connection first."
                          onClick={() => setRotateConfirm(true)}
                        >
                          Rotate key
                        </Button>
</div></Disclosure>
                    </div>
                  </div>
              )}
              {(mode !== "direct" || lan) && (
                <Button small icon="settings" onClick={() => setAdvanced(true)}>
                  Advanced connection options
                </Button>
              )}
              <h3 className="connection-client-heading">Client instructions</h3>
              <div className="tabs connection-modes" aria-label="Client">
                {(
                  [
                    ["opencode", "OpenCode"],
                    ["pi", "Pi agent"],
                    ["other", "Other apps"],
                    ["curl", "Test with cURL"],
                  ] as const
                ).map(([id, label]) => (
                  <button
                    key={id}
                    className={`tab ${harness === id ? "active" : ""}`}
                    onClick={() => setHarness(id)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              {!connectionReady ? (
                <p className="form-help">Complete the connection setup above to get the client instructions.</p>
              ) : !profiles.length ? (
                <Empty
                  icon="layers"
                  title="No API profiles are exposed"
                  action={
                    <Button onClick={onOpenLibrary}>Open model library</Button>
                  }
                >
                  Create and enable an API profile before connecting a client.
                </Empty>
              ) : (
                <>
                  <div className="form-field connection-profile-picker">
                    <label htmlFor="connection-profile">Example profile</label>
                    <Select
                      id="connection-profile"
                      value={alias}
                      onChange={(event) => setExampleAlias(event.target.value)}
                    >
                      {profiles.map((profile) => (
                        <option key={profile.id} value={profile.apiAlias}>
                          {profile.name || profile.apiAlias} ·{" "}
                          {profile.apiAlias}
                        </option>
                      ))}
                    </Select>
                  </div>
                  {harness === "opencode" && (
                    <>
                      <div className="step-list">
                        <Step n={1} title="Add Llama Deck as a custom provider">
                          Choose an OpenAI-compatible custom provider and enter these fields. If your OpenCode version uses configuration files, use the configuration in the next step.
                          <FieldList>
                            <CopyField
                              label="Provider ID"
                              value="llama-deck"
                              onCopy={onCopy}
                            />
                            <CopyField
                              label="Provider name"
                              value="Llama Deck"
                              onCopy={onCopy}
                            />
                            <CopyField label="Base URL" value={config.api} onCopy={onCopy} />
                          {selectedFields}
                          </FieldList>
                          <p className="form-help">
                            <strong>API key:</strong> {keyHelp}
                          </p>
                        </Step>
                        <Step
                          n={2}
                          title="Include context and reasoning metadata"
                        >
                          The ready-made configuration below includes the full
                          profile list and known limits/capabilities. Merge its{" "}
                          <code>provider.llama-deck</code> entry into the
                          client’s <code>opencode.json</code>, preserving other
                          providers.{" "}
                          {network && (
                            <>
                              Then run <code>/connect</code>, choose{" "}
                              <strong>Other</strong>, enter{" "}
                              <code>llama-deck</code>, and paste your API key.
                              This export uses that stored credential.
                            </>
                          )}
                          <Config
                            text={config.opencodeStoredKey}
                            onCopy={onCopy}
                            title="OpenCode 1.x · ready-made configuration"
                          />
                        </Step>
                        <Step
                          n={3}
                          title="Select the profile in your conversation"
                        >
                          Open the model picker or run <code>/models</code> and
                          select{" "}
                          <strong>Llama Deck → {selected.name || alias}</strong>
                          . Adding a provider alone does not switch an existing
                          conversation’s model.
                        </Step>
                      </div>
                      <p className="form-help">
                        This export uses the stable OpenCode 1.x schema. Preview
                        releases may use a different schema.{" "}
                        <a
                          href="https://opencode.ai/docs/providers/#custom-provider"
                          target="_blank"
                          rel="noreferrer"
                        >
                          Official custom-provider instructions
                        </a>
                      </p>
                      {network && (
                        <Disclosure className="connection-details" summary="Advanced · use an environment variable instead">
                          <p className="form-help">
                            Start the client with{" "}
                            <code>LLAMA_DECK_API_KEY</code> set. This
                            alternative export references that variable instead
                            of a saved provider credential.
                          </p>
                          <Code text={config.opencode} onCopy={onCopy} />
                        </Disclosure>
                      )}
                    </>
                  )}
                  {harness === "pi" && (
                    <div className="step-list">
                      <Step
                        n={1}
                        title="Save the generated model configuration"
                      >
                        Pi uses a configuration file rather than a provider
                        form. Merge the <code>providers.llama-deck</code> entry
                        into <code>~/.pi/agent/models.json</code>, preserving
                        other providers.
                        <Config
                          text={config.pi}
                          onCopy={onCopy}
                          title="Pi · models.json"
                        />
                      </Step>
                      <Step n={2} title="Set the credential">
                        {network ? (
                          <>
                            Set an environment variable named{" "}
                            <code>LLAMA_DECK_API_KEY</code> to your API key in
                            the process that launches Pi. The exported{" "}
                            <code>apiKey</code> uses{" "}
                            <code>$LLAMA_DECK_API_KEY</code>
                            environment interpolation. Pi resolves it and sends
                            Bearer authentication.
                          </>
                        ) : (
                          <>
                            The exported dummy key <code>local</code> is
                            sufficient for loopback.
                          </>
                        )}
                      </Step>
                      <Step n={3} title="Choose the profile">
                        Run <code>/model</code> to reload the file and select{" "}
                        <strong>{selected.name || alias}</strong>.{" "}
                        <a
                          href="https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/models.md"
                          target="_blank"
                          rel="noreferrer"
                        >
                          Official Pi model configuration
                        </a>
                      </Step>
                    </div>
                  )}
                  {harness === "other" && (
                    <div className="step-list">
                      <Step
                        n={1}
                        title="Choose a custom OpenAI-compatible provider"
                      >
                        Select <strong>Chat Completions</strong> as the
                        protocol. This includes clients such as DeepSeek Harness
                        when they expose a custom provider form; exact labels
                        depend on the client version.
                        <FieldList>
                          <CopyField label="Base URL" value={config.api} onCopy={onCopy} />
                          {selectedFields}
                        </FieldList>
                        <p className="form-help">
                          <strong>API key:</strong> {keyHelp}
                        </p>
                      </Step>
                      <Step n={2} title="Discover the model catalog">
                        Use the client’s fetch/refresh-models action if
                        available. Otherwise add the profile IDs listed here
                        manually using their API profile IDs.{" "}
                        {contextFor(selected) !== null && (
                          <>
                            For this profile, the context window is{" "}
                            <strong>
                              {contextFor(selected)?.toLocaleString()} tokens
                            </strong>
                            .
                          </>
                        )}
                      </Step>
                      <Step n={3} title="Select it and send a message">
                        The provider loads the requested profile automatically.
                        Configure tools, web search and file access in your
                        client.
                      </Step>
                    </div>
                  )}
                  {harness === "curl" && (
                    <>
                      <p className="form-help">
                        Run this on the client. A successful response confirms
                        that this client can reach inference.{" "}
                        {network && (
                          <>
                            First set <code>LLAMA_DECK_API_KEY</code> to the
                            copied key.{" "}
                            {secure && managedCa && (
                              <>
                                Keep the exported <code>llama-deck-ca.crt</code>{" "}
                                in the terminal’s current folder; the command
                                includes it.
                              </>
                            )}
                          </>
                        )}
                      </p>
                      <div
                        className="tabs connection-client-tabs"
                        aria-label="Command shell"
                      >
                        <button
                          className={`tab ${
                            clientOs !== "windows" ? "active" : ""
                          }`}
                          onClick={() => setClientOs("mac")}
                        >
                          macOS / Linux shell
                        </button>
                        <button
                          className={`tab ${
                            clientOs === "windows" ? "active" : ""
                          }`}
                          onClick={() => setClientOs("windows")}
                        >
                          Windows PowerShell
                        </button>
                      </div>
                      <Code
                        text={config.curlFor(
                          alias,
                          clientOs === "windows" ? "powershell" : "posix",
                          secure && managedCa
                        )}
                        onCopy={onCopy}
                      />
                    </>
                  )}
                </>
              )}
              </div>
            </div>
          </Panel>
        </div>
        <div className="stack">
          <Panel
            title="API profile catalog"
            icon="layers"
            subtitle="Profile IDs available to clients."
            action={<Badge tone="neutral">{profiles.length}</Badge>}
          >
            {profiles.length ? (
              <div className="profile-catalog">
                {profiles.map((profile) => (
                  <div className="profile-catalog-row" key={profile.id}>
                    <div className="catalog-id-row">
                      <strong>{profile.apiAlias}</strong>
                      <button
                        className="icon-button"
                        aria-label={`Copy profile ID ${profile.apiAlias}`}
                        onClick={() => onCopy(profile.apiAlias)}
                      >
                        <Icon name="copy" />
                      </button>
                    </div>
                    <span>{profile.name}</span>
                    <div>
                      <Badge tone="neutral">
                        {contextFor(profile)?.toLocaleString() || "Unknown"}{" "}
                        context
                      </Badge>
                      {profile.draft && (
                        <Badge tone="neutral">
                          {profile.draft.specType === "draft-dflash"
                            ? "DFlash"
                            : "Draft"}
                        </Badge>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <Empty icon="layers" title="No exposed profiles" />
            )}
          </Panel>
          <Disclosure className="connection-troubleshooting" summary="Troubleshooting">
              <p>
                <strong>Timeout:</strong> check the address, VPN, provider, and
                host firewall. The provider’s self-check cannot prove access from
                another computer.
              </p>
              <p>
                <strong>Certificate error:</strong> trust the issuing CA on the
                client and use the exact hostname in the certificate. Do not
                disable TLS verification.
              </p>
              <p>
                <strong>401:</strong> copy the current API key again. Rotating
                it invalidates old keys.
              </p>
              <p>
                <strong>No models:</strong> expose API profiles, refresh the
                client’s catalog, then select one in the conversation.
              </p>
              <p>
                Only inference requests are shared through this connection. Files, downloads,
                settings and provider administration stay private.
              </p>
          </Disclosure>
        </div>
      </div>
      {advanced && (
        <AdvancedConnections
          settings={settings}
          runnerRunning={runnerRunning}
          busy={busySaving || !!operation}
          native={native}
          onSaveRemote={onSaveRemote}
          onSaveLocalPort={onSaveLocalPort}
          onSaveConnection={onSaveConnection}
          onError={onError}
          onClose={() => setAdvanced(false)}
        />
      )}
      {rotateConfirm && (
        <Modal
          title="Rotate API key?"
          description="Existing clients will need the new key. Requests already accepted by the provider may continue."
          onClose={() => !operation && setRotateConfirm(false)}
          footer={
            <>
              <Button
                disabled={!!operation}
                onClick={() => setRotateConfirm(false)}
              >
                Cancel
              </Button>
              <Button
                busy={operation === "rotate-key"}
                disabled={!!operation}
                onClick={() =>
                  void perform("rotate-key", async () => {
                    if (onRotateKey) {
                      setApiKey(await onRotateKey());
                      setRotateConfirm(false);
                    }
                  })
                }
              >
                Rotate key
              </Button>
            </>
          }
        >
          <p className="form-help">
            Copy the new key into each client after rotating it.
          </p>
        </Modal>
      )}
    </>
  );
}

function ConnectionHealth({ health }: { health: RemoteHealthCheck }) {
  const passed = connectionHealthPassed(health);
  const missing = connectionHealthChecks(health)
    .filter(([, verified]) => verified !== true)
    .map(([label]) => label);
  const checkedAt = new Date(health.checkedAt);
  const hasTime = !Number.isNaN(checkedAt.getTime());
  return (
    <section
      className="connection-health-result"
      role="status"
      aria-label="Server connection check"
    >
      <div className="connection-health-header">
        <Badge tone={passed ? "success" : "warning"}>
          {passed ? "Server checks passed" : "Connection needs attention"}
        </Badge>
        {hasTime && (
          <time dateTime={health.checkedAt}>
            Checked{" "}
            {checkedAt.toLocaleTimeString([], {
              hour: "2-digit",
              minute: "2-digit",
            })}
          </time>
        )}
      </div>
      {health.error && <p>{health.error}</p>}
      {!passed && missing.length > 0 && (
        <p>Not verified: {missing.join(", ")}.</p>
      )}
      {passed && (
        <p>Listener, TLS identity, API key and inference API verified.</p>
      )}
      <p className="connection-health-scope">
        Checked on the provider computer. Client certificate trust and internet
        reachability are not tested.
      </p>
    </section>
  );
}

function TrustGuide({
  os,
  setOs,
  onCopy,
}: {
  os: ClientOs;
  setOs: (os: ClientOs) => void;
  onCopy: (value: string) => void;
}) {
  return (
    <Disclosure className="connection-details" summary="Client certificate setup">
      <div
        className="tabs connection-client-tabs"
        aria-label="Client operating system"
      >
        {(
          [
            ["mac", "macOS"],
            ["windows", "Windows"],
            ["linux", "Linux"],
          ] as const
        ).map(([id, label]) => (
          <button
            className={`tab ${os === id ? "active" : ""}`}
            key={id}
            onClick={() => setOs(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {os === "mac" && (
        <p className="form-help">
          Open Keychain Access, select the login keychain and import{" "}
          <code>llama-deck-ca.crt</code>. Open that certificate, expand Trust,
          set SSL to Always Trust, then close and approve. Verify that it is the
          CA exported by your provider before trusting it.
        </p>
      )}
      {os === "windows" && (
        <p className="form-help">
          Open <code>certmgr.msc</code>. Under Current User → Trusted Root
          Certification Authorities → Certificates, choose All Tasks → Import
          and import <code>llama-deck-ca.crt</code>. Confirm the certificate
          belongs to your provider.
        </p>
      )}
      {os === "linux" && (
        <p className="form-help">
          Import the CA in your client’s certificate settings where supported.
          System trust differs by distribution: Debian/Ubuntu use{" "}
          <code>update-ca-certificates</code>; Fedora uses{" "}
          <code>update-ca-trust</code>. For Node-based agents, the scoped
          runtime setting below avoids changing system trust.
        </p>
      )}
      <p className="form-help">
        Node-based clients such as Pi may use their own trust store. Set this
        before starting the client, replacing the path with the saved
        certificate’s full path, then restart the client. Desktop applications
        must inherit it too.
      </p>
      <Code
        text={
          os === "windows"
            ? '$env:NODE_EXTRA_CA_CERTS = "C:\\Users\\you\\llama-deck-ca.crt"'
            : 'export NODE_EXTRA_CA_CERTS="$HOME/llama-deck-ca.crt"'
        }
        onCopy={onCopy}
      />
      <p className="form-help">
        A client that uses another TLS runtime may require its own CA setting. A
        publicly trusted custom certificate avoids private-CA setup.
      </p>
    </Disclosure>
  );
}
function CopyField({
  label,
  value,
  onCopy,
  prominent = false,
  disabled = false,
  disabledReason = "Choose a valid address first.",
}: {
  label: string;
  value: string;
  onCopy: (value: string) => void;
  prominent?: boolean;
  disabled?: boolean;
  disabledReason?: string;
}) {
  return (
    <div className={`connection-copy-field ${prominent ? "prominent" : ""}`}>
      <span>{label}</span>
      <div>
        <code>{value}</code>
        <ControlHint reason={disabled ? disabledReason : `Copy ${label}`}>
          <button
            className="icon-button"
            aria-label={`Copy ${label}`}
            disabled={disabled}
            onClick={() => onCopy(value)}
          >
            <Icon name="copy" />
          </button>
        </ControlHint>
      </div>
    </div>
  );
}
function FieldList({ children }: { children: ReactNode }) {
  return <div className="connection-field-list">{children}</div>;
}
function Config({
  text,
  onCopy,
  title,
}: {
  text: string;
  onCopy: (value: string) => void;
  title: string;
}) {
  return (
    <Disclosure className="connection-details" summary={title}>
      <Code text={text} onCopy={onCopy} />
    </Disclosure>
  );
}
function Code({
  text,
  onCopy,
}: {
  text: string;
  onCopy: (value: string) => void;
}) {
  return (
    <div className="code-wrap">
      <button
        className="code-copy"
        aria-label="Copy configuration"
        onClick={() => onCopy(text)}
      >
        <Icon name="copy" />
      </button>
      <pre className="code-block">{text}</pre>
    </div>
  );
}
function Step({
  n,
  title,
  children,
}: {
  n: number;
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="step-row">
      <span className="step-number">{n}</span>
      <div className="step-copy">
        <h3>{title}</h3>
        <div className="connection-step-body">{children}</div>
      </div>
    </div>
  );
}

interface ConnectionPreferences {
  lanAddress: string;
  vpnHost: string;
  sshHost: string;
  sshUser: string;
  localPort: string;
  sshPort: string;
  identityFile: string;
}
function readConnectionPreferences(): ConnectionPreferences {
  const defaults: ConnectionPreferences = {
    lanAddress: "",
    vpnHost: "",
    sshHost: "",
    sshUser: "",
    localPort: "18082",
    sshPort: "22",
    identityFile: "",
  };
  try {
    const saved: unknown = JSON.parse(
      localStorage.getItem("llama-deck.connections.v1") || "{}"
    );
    if (!saved || typeof saved !== "object") return defaults;
    return Object.fromEntries(
      Object.entries(defaults).map(([key, fallback]) => [
        key,
        typeof (saved as Record<string, unknown>)[key] === "string"
          ? (saved as Record<string, string>)[key]
          : fallback,
      ])
    ) as unknown as ConnectionPreferences;
  } catch {
    return defaults;
  }
}

function AdvancedConnections({
  settings,
  runnerRunning,
  busy,
  native,
  onSaveRemote,
  onSaveLocalPort,
  onSaveConnection,
  onClose,
  onError,
}: {
  settings: Settings;
  runnerRunning: boolean;
  busy: boolean;
  native: boolean;
  onSaveRemote?: (remote: Settings["remoteAccess"]) => Promise<void>;
  onSaveLocalPort?: (port: number) => Promise<void>;
  onSaveConnection?: (
    patch: Partial<Pick<Settings, "apiPort" | "remoteAccess" | "lanAccess">>
  ) => Promise<void>;
  onClose: () => void;
  onError?: (message: string) => void;
}) {
  const [draft, setDraft] = useState({ ...settings.remoteAccess });
  const [remotePort, setRemotePort] = useState(
    String(settings.remoteAccess.port)
  );
  const [localPort, setLocalPort] = useState(String(settings.apiPort));
  const [saving, setSaving] = useState(false);
  const [discard, setDiscard] = useState(false);
  const dirtyRemote =
    JSON.stringify(draft) !== JSON.stringify(settings.remoteAccess) ||
    remotePort !== String(settings.remoteAccess.port);
  const dirtyLocal = localPort !== String(settings.apiPort);
  const [lanPort, setLanPort] = useState(String(settings.lanAccess.port));
  const dirtyLan = lanPort !== String(settings.lanAccess.port);
  const dirty = dirtyRemote || dirtyLocal || dirtyLan;
  const update = <K extends keyof Settings["remoteAccess"]>(
    key: K,
    value: Settings["remoteAccess"][K]
  ) => setDraft((previous) => ({ ...previous, [key]: value }));
  const close = () => {
    if (saving) return;
    if (dirty) setDiscard(true);
    else onClose();
  };
  const save = async () => {
    setSaving(true);
    try {
      const patch: Partial<
        Pick<Settings, "apiPort" | "remoteAccess" | "lanAccess">
      > = {};
      if (dirtyLocal) {
        const port = Number(localPort);
        if (!Number.isInteger(port) || port < 1024 || port > 65535)
          throw new ConnectionFieldError("local-api-port",
            "The local API port must be a whole number from 1024 to 65535."
          );
        if (runnerRunning)
          throw new Error(
            "Stop the provider before changing its local API port."
          );
        patch.apiPort = port;
      }
      if (dirtyLan) {
        const port = Number(lanPort);
        if (!Number.isInteger(port) || port < 1024 || port > 65535)
          throw new ConnectionFieldError("lan-http-port",
            "The LAN port must be a whole number from 1024 to 65535."
          );
        patch.lanAccess = { ...settings.lanAccess, port };
      }
      if (dirtyRemote) {
        const port = Number(remotePort);
        if (!Number.isInteger(port) || port < 1024 || port > 65535)
          throw new ConnectionFieldError("remote-port",
            "The HTTPS port must be a whole number from 1024 to 65535."
          );
        if (draft.advertisedHost.trim()) validateHost("remote-host", draft.advertisedHost.trim(), port);
        const bind = draft.bindAddress.trim();
        const ipv4 = /^(\d{1,3}\.){3}\d{1,3}$/.test(bind) && bind.split(".").every(part => Number(part) <= 255);
        let ipv6 = false;
        try { ipv6 = bind.includes(":") && !!new URL(`http://[${bind}]`).hostname; } catch { /* Invalid IPv6. */ }
        if (!ipv4 && !ipv6) throw new ConnectionFieldError("remote-bind", "Enter an IPv4 or IPv6 interface address.");
        patch.remoteAccess = { ...draft, port };
      }
      // Validate the entire draft first; the desktop persists one atomic settings update.
      if (onSaveConnection) await onSaveConnection(patch);
      else if (
        patch.apiPort !== undefined &&
        !patch.remoteAccess &&
        !patch.lanAccess &&
        onSaveLocalPort
      )
        await onSaveLocalPort(patch.apiPort);
      else if (
        patch.remoteAccess &&
        patch.apiPort === undefined &&
        !patch.lanAccess &&
        onSaveRemote
      )
        await onSaveRemote(patch.remoteAccess);
      else
        throw new Error(
          "Connection controls are unavailable. Reopen this page using the desktop app."
        );
      onClose();
    } catch (problem) {
      if (problem instanceof ConnectionFieldError) reportFieldError(problem.field, problem.message);
      else onError?.(problem instanceof Error ? problem.message : String(problem));
      setDiscard(false);
    } finally {
      setSaving(false);
    }
  };
  if (discard)
    return (
      <Modal
        title="Unsaved connection changes"
        onClose={() => setDiscard(false)}
        description="Save these changes or discard them before leaving."
        footer={
          <>
            <Button onClick={() => setDiscard(false)}>Keep editing</Button>
            <Button onClick={onClose}>Discard changes</Button>
            <Button
              busy={saving}
              disabled={busy || saving || !native}
              validate onClick={() => void save()}
            >
              Save changes
            </Button>
          </>
        }
      >
        <p className="form-help">
          Closing this dialog returns to your connection settings.
        </p>
      </Modal>
    );
  return (
    <Modal
      title="Advanced connections"
      description="Custom addresses, ports and certificates."
      onClose={close}
      footer={
        <>
          <Button disabled={saving} onClick={close}>
            Cancel
          </Button>
          <Button
            disabled={!native || !dirty || busy || saving}
            busy={saving}
            validate onClick={() => void save()}
          >
            Save changes
          </Button>
        </>
      }
    >
      <div className="stack connection-advanced-form">
        <div className="form-field">
          <label htmlFor="lan-http-port">LAN HTTP port</label>
          <input
            id="lan-http-port" type="number" min={1024} max={65535} step={1}
            className="text-input"
            inputMode="numeric"
            value={lanPort}
            onChange={(event) => setLanPort(event.target.value)}
          />
        </div>
        <div className="form-field">
          <label htmlFor="remote-host">DNS or public address</label>
          <input
            id="remote-host"
            className="text-input"
            value={draft.advertisedHost}
            placeholder="provider.example.net"
            onChange={(event) => update("advertisedHost", event.target.value)}
          />
          <p className="form-help">
            A hostname or IP, without https://, port or path. This adds a
            certificate name; it does not create DNS, a VPN or router
            forwarding.
          </p>
        </div>
        <div className="connection-form-grid">
          <div className="form-field">
            <label htmlFor="remote-port">HTTPS port</label>
            <input
              id="remote-port" type="number" min={1024} max={65535} step={1}
              className="text-input"
              inputMode="numeric"
              value={remotePort}
              onChange={(event) => setRemotePort(event.target.value)}
            />
          </div>
          <div className="form-field">
            <label htmlFor="remote-bind">Listen on interface</label>
            <input
              id="remote-bind"
              className="text-input"
              value={draft.bindAddress}
              onChange={(event) => update("bindAddress", event.target.value)}
            />
            <p className="form-help">
              0.0.0.0 listens on IPv4 interfaces. An exact interface IP
              restricts access.
            </p>
          </div>
        </div>
        <Disclosure className="connection-details" summary="Custom TLS certificate">
          <p className="form-help">
            Leave both paths empty to use the managed CA and automatically
            covered LAN addresses. A custom certificate must cover the address
            the client uses. Include issuer certificates in its PEM chain for
            the local server check.
          </p>
          <div className="form-field connection-actions">
            <label htmlFor="remote-cert">
              Certificate PEM path on the provider
            </label>
            <input
              id="remote-cert"
              className="text-input"
              value={draft.certificatePath}
              onChange={(event) =>
                update("certificatePath", event.target.value)
              }
            />
          </div>
          <div className="form-field connection-actions">
            <label htmlFor="remote-key">
              Private key PEM path on the provider
            </label>
            <input
              id="remote-key"
              className="text-input"
              value={draft.privateKeyPath}
              onChange={(event) => update("privateKeyPath", event.target.value)}
            />
          </div>
        </Disclosure>
        <Disclosure className="connection-details" summary="Local API port">
          <div className="form-field connection-actions">
            <label htmlFor="local-api-port">Loopback inference port</label>
            <ControlHint
              reason={
                runnerRunning
                  ? "Stop the provider using its control above before changing the port."
                  : "Only apps on this computer and SSH forwarding use this port."
              }
            >
              <input
                id="local-api-port" type="number" min={1024} max={65535} step={1}
                className="text-input"
                inputMode="numeric"
                value={localPort}
                disabled={
                  runnerRunning || (!onSaveLocalPort && !onSaveConnection)
                }
                onChange={(event) => setLocalPort(event.target.value)}
              />
            </ControlHint>
            <p className="form-help">
              This endpoint stays on 127.0.0.1.{" "}
              {runnerRunning
                ? "Stop the provider to change it."
                : "Update existing local clients and SSH tunnels if you change it."}
            </p>
          </div>
        </Disclosure>
      </div>
    </Modal>
  );
}
