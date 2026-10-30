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
import { api } from "./lib/bridge";
import { ApiKeys } from "./ApiKeys";
import type { ConnectionSetupStatus } from "./lib/types";
import { Icon } from "./icons";
import { Disclosure } from "./Disclosure";
import { reportFieldError } from "./FieldErrors";

class ConnectionFieldError extends Error {
  constructor(
    readonly field: string,
    message: string,
  ) {
    super(message);
  }
}
function validateHost(
  field: string,
  host: string,
  port: number,
  publicAddress = false,
) {
  try {
    networkEndpoint(host, port);
  } catch {
    throw new ConnectionFieldError(
      field,
      "Enter a hostname or IP without a scheme, port or path.",
    );
  }
  if (publicAddress && isLocalHost(host))
    throw new ConnectionFieldError(
      field,
      "Use your router’s public IP or a domain pointing to it. For a private address, choose LAN.",
    );
}
function checkHost(
  field: string,
  host: string,
  port: number,
  publicAddress = false,
) {
  if (!host.trim()) return;
  try {
    validateHost(field, host.trim(), port, publicAddress);
  } catch (error) {
    if (error instanceof ConnectionFieldError)
      reportFieldError(error.field, error.message);
  }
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
  return (
    !!connectionAddresses([host]).length ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host === "0.0.0.0" ||
    host.startsWith("127.") ||
    host === "::" ||
    host === "::1" ||
    /^(fc|fd|fe[89ab])[0-9a-f:]*:/i.test(host)
  );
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
    patch: Partial<Pick<Settings, "apiPort" | "remoteAccess" | "lanAccess">>,
  ) => Promise<void>;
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
  const [setup, setSetup] = useState<ConnectionSetupStatus | null>(null);
  const [detectedPublic, setDetectedPublic] = useState("");
  const [publicPort, setPublicPort] = useState(
    String(settings.remoteAccess.port),
  );
  const [lanHost, setLanHost] = useState(settings.lanAccess.advertisedHost);
  const [lanPort, setLanPort] = useState(String(settings.lanAccess.port));
  useEffect(() => {
    if (native && mode === "ssh")
      void api
        .connectionSetupStatus()
        .then(setSetup)
        .catch((e) => onError?.(String(e)));
  }, [native, mode]);
  useEffect(() => {
    if (native && route === "public")
      void api
        .publicIp()
        .then(setDetectedPublic)
        .catch(() => {});
  }, [native, route]);
  useEffect(() => {
    setPublicPort(String(settings.remoteAccess.port));
    setLanPort(String(settings.lanAccess.port));
    setLanHost(settings.lanAccess.advertisedHost);
  }, [settings.remoteAccess.port, settings.lanAccess]);
  const [advanced, setAdvanced] = useState(false);
  const [publicHost, setPublicHost] = useState(
    settings.remoteAccess.advertisedHost,
  );
  useEffect(
    () => setPublicHost(settings.remoteAccess.advertisedHost),
    [settings.remoteAccess.advertisedHost],
  );
  const [preferences, setPreferences] = useState(readConnectionPreferences);
  const updatePreference = (key: keyof ConnectionPreferences, value: string) =>
    setPreferences((previous) => ({ ...previous, [key]: value }));
  useEffect(() => {
    try {
      localStorage.setItem(
        "llama-deck.connections.v1",
        JSON.stringify(preferences),
      );
    } catch {
      /* Optional non-secret client convenience. */
    }
  }, [preferences]);
  const addresses = connectionAddresses(serverAddresses);
  const lanAddresses = addresses.filter((address) => !isVpnAddress(address));
  const localHostname = hostname
    ? hostname.replace(/\.local$/i, "") + ".local"
    : "";
  const selectedLan =
    lanStatus?.running && lanStatus.url
      ? new URL(lanStatus.url).hostname
      : settings.lanAccess.advertisedHost ||
        (preferredAddress && lanAddresses.includes(preferredAddress)
          ? preferredAddress
          : lanAddresses[0] || "");
  const remoteUrl =
    remoteStatus?.url ||
    (settings.remoteAccess.advertisedHost
      ? origin(settings.remoteAccess.advertisedHost, settings.remoteAccess.port)
      : null);
  const advertisedHost = remoteUrl
    ? new URL(remoteUrl).hostname.replace(/^\[|\]$/g, "")
    : settings.remoteAccess.advertisedHost;
  const remotePort = remoteStatus?.running
    ? (remoteStatus.port ?? settings.remoteAccess.port)
    : settings.remoteAccess.port;
  const networkHost=route === "lan" ? selectedLan : advertisedHost || detectedPublic;
  const network = mode === "direct";
  const lan = network && route === "lan";
  const secure = network && !lan;
  const accessEnabled = lan
    ? settings.lanAccess.enabled
    : settings.remoteAccess.enabled;
  const managedCa = remoteStatus?.running
    ? !!remoteStatus.caCertificate
    : !settings.remoteAccess.certificatePath;
  let targetUrl: string | null = null;
  let targetError = "";
  if (lan) {
    try {
      const liveHost =
        lanStatus?.running && lanStatus.url
          ? new URL(lanStatus.url).hostname
          : selectedLan;
      targetUrl = lanEndpoint(
        `http://${liveHost}:${settings.lanAccess.port}/v1`,
      );
    } catch (error) {
      targetError = error instanceof Error ? error.message : String(error);
    }
    if (lanStatus?.error) targetError = lanStatus.error;
  }
  if (secure) {
    if (!networkHost)
      targetError = "The public IP is unavailable. Enter a public IP or domain.";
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
      targetError =
        "This is a private address. Enter your router’s public IP or a domain pointing to it, or choose LAN.";
    if (
      !targetError &&
      remoteStatus?.running &&
      !listenerCoversAddress(
        networkHost,
        remoteStatus?.coveredAddresses,
        remoteStatus?.bindAddress ?? undefined,
      )
    ) {
      targetError = !remoteStatus?.coveredAddresses
        ? "This provider has not reported certificate coverage. Restart it using the current app to verify this address."
        : !remoteStatus.coveredAddresses.some(
              (host) => host.toLowerCase() === networkHost.toLowerCase(),
            )
          ? managedCa
            ? "Restart the provider to include this detected address in its managed certificate. The trusted CA stays the same."
            : "The running custom certificate does not cover this address. Use its configured hostname with local DNS, or supply a certificate that includes this IP."
          : "The HTTPS listener is bound to a different interface. In Connection settings, select this interface or 0.0.0.0, then restart the provider.";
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
        "Enter a username and host separately, without spaces or SSH options.",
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
      : 18082,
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
      if (error instanceof ConnectionFieldError)
        reportFieldError(error.field, error.message);
      else onError?.(error instanceof Error ? error.message : String(error));
    } finally {
      setOperation("");
    }
  };
  const toggleSecure = () =>
    void perform("secure", async () => {
      if (!onSaveRemote) return;

      await onSaveRemote({
        ...settings.remoteAccess,
        enabled: !settings.remoteAccess.enabled,
        advertisedHost: settings.remoteAccess.advertisedHost,
        bindAddress: settings.remoteAccess.bindAddress || "0.0.0.0",
        port: settings.remoteAccess.port || 8443,
      });
    });
  const contextFor = (profile: (typeof profiles)[number]) =>
    profileContext(profile, settings.contextSize, library);
  const keyHelp = network
    ? "Paste a key created in API keys. Existing keys cannot be revealed; rotate a key if you need a new copy."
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
        description="Connect a harness to your API profiles."
      />
      <div className="connections-layout">
        <div className="stack">
          <Panel
            title="Connect a harness"
            icon="plug"
            action={
              <Button small icon="settings" onClick={() => setAdvanced(true)}>
                Connection settings
              </Button>
            }
          >
            <div className="panel-body">
              <div
                className="connection-choice-grid"
                role="group"
                aria-label="Connection method"
              >
                {(
                  [
                    ["local", "Local computer", "Local endpoint"],
                    ["lan", "LAN", "HTTP · same network"],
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
                  For a harness running on this same computer.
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
                          : "Encrypted inference with an API key."}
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
                                      bindAddress:
                                        settings.lanAccess.bindAddress ||
                                        "0.0.0.0",
                                    },
                                  });
                              })
                          : toggleSecure
                      }
                      disabled={
                        !native ||
                        busySaving ||
                        !!operation ||
                        (lan ? !onSaveConnection : !onSaveRemote)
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
                  {accessEnabled && (
                    <>
                      <div className="connection-address-card">
                        <div className="connection-address-heading">
                          <strong>
                            {lan ? "LAN address" : "Public address"}
                          </strong>
                        </div>
                        <div className="connection-address-fields">
                          <div className="form-field">
                            <label htmlFor={lan ? "lan-host" : "public-host"}>
                              {lan ? "Local IP" : "Public IP or domain"}
                            </label>
                            <input
                              id={lan ? "lan-host" : "public-host"}
                              className="text-input"
                              value={lan ? lanHost : publicHost}
                              placeholder={`Leave blank to use ${lan ? selectedLan || "the detected LAN IP" : detectedPublic || "the detected public IP"} (auto-fetched)`}
                              onBlur={() =>
                                checkHost(
                                  lan ? "lan-host" : "public-host",
                                  lan ? lanHost : publicHost,
                                  lan ? Number(lanPort) : Number(publicPort),
                                  !lan,
                                )
                              }
                              onChange={(e) =>
                                lan
                                  ? setLanHost(e.target.value)
                                  : setPublicHost(e.target.value)
                              }
                            />
                          </div>
                          <div className="form-field">
                            <label htmlFor={lan ? "lan-port" : "public-port"}>
                              Port
                            </label>
                            <input
                              id={lan ? "lan-port" : "public-port"}
                              className="text-input"
                              type="number"
                              min={1024}
                              max={65535}
                              value={lan ? lanPort : publicPort}
                              onChange={(e) =>
                                lan
                                  ? setLanPort(e.target.value)
                                  : setPublicPort(e.target.value)
                              }
                            />
                          </div>
                        </div>
                        <div className="connection-address-footer">
                          <Button
                            small
                            busy={operation === "address"}
                            disabled={
                              !native ||
                              busySaving ||
                              !!operation ||
                              (lan
                                ? lanHost ===
                                    settings.lanAccess.advertisedHost &&
                                  lanPort === String(settings.lanAccess.port)
                                : publicHost ===
                                    settings.remoteAccess.advertisedHost &&
                                  publicPort ===
                                    String(settings.remoteAccess.port))
                            }
                            onClick={() =>
                              void perform("address", async () => {
                                const port = Number(lan ? lanPort : publicPort);
                                const host = (
                                  lan ? lanHost : publicHost
                                ).trim();
                                if (
                                  !Number.isInteger(port) ||
                                  port < 1024 ||
                                  port > 65535
                                )
                                  throw new ConnectionFieldError(
                                    lan ? "lan-port" : "public-port",
                                    "Enter a whole port number from 1024 to 65535.",
                                  );
                                if (host)
                                  validateHost(
                                    lan ? "lan-host" : "public-host",
                                    host,
                                    port,
                                    !lan,
                                  );
                                if (lan) {
                                  if (host && !lanAddresses.includes(host))
                                    throw new ConnectionFieldError(
                                      "lan-host",
                                      "Use an IP assigned to this computer’s local network.",
                                    );
                                  await onSaveConnection?.({
                                    lanAccess: {
                                      ...settings.lanAccess,
                                      advertisedHost: host,
                                      port,
                                    },
                                  });
                                } else
                                  await onSaveRemote?.({
                                    ...settings.remoteAccess,
                                    advertisedHost: host,
                                    port,
                                  });
                              })
                            }
                          >
                            Save address
                          </Button>
                        </div>
                        {!lan && (
                          <p className="form-help">
                            Forward this HTTPS port on your router to this
                            computer. Your harness must trust the certificate
                            below. Automatic detection cannot determine whether
                            your ISP allows incoming connections.
                          </p>
                        )}
                      </div>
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
                            : accessEnabled
                              ? "Starts with provider"
                              : "Sharing off"}
                        </Badge>
                      </div>
                      {lan && (
                        <p className="form-help">
                          Keep the LAN HTTP port out of router port-forwarding
                          rules.
                        </p>
                      )}
                      {secure && (
                        <Disclosure
                          key={route}
                          className="connection-details"
                          summary="Certificate and connection check"
                          defaultOpen={accessEnabled && !connectionReady}
                        >
                          <div className="step-list connection-setup-steps">
                            <Step n={1} title="Verify HTTPS">
                              Start the provider with HTTPS enabled. The check
                              verifies the listener, certificate and API key.
                              The certificate must cover the public address
                              selected above.
                              <div className="inline-actions connection-actions">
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
                                    <code>{advertisedHost}</code>. This route
                                    uses{" "}
                                    <code>
                                      {networkHost ||
                                        "an address you select above"}
                                    </code>
                                    . A listener check verifies the configured
                                    address; the real client must test the
                                    selected route.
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
                                  Export this installation’s public CA
                                  certificate, transfer it to the client over a
                                  trusted channel, and save it as{" "}
                                  <code>llama-deck-ca.crt</code>. Your client
                                  must trust this CA as well as send the API
                                  key.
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
                                  {route === "public" && (
                                    <p className="form-help">
                                      This works with either a public IP or a
                                      domain. To avoid importing a CA on each
                                      client, use a publicly trusted certificate
                                      in Connection settings. The app does not
                                      obtain or renew public certificates.
                                    </p>
                                  )}
                                </>
                              ) : (
                                <>
                                  A publicly trusted certificate needs no
                                  import. For a private CA, import the issuer
                                  into the client’s trust store and runtime. The
                                  URL must use a name or IP included in the
                                  running certificate.
                                </>
                              )}
                            </Step>
                          </div>
                        </Disclosure>
                      )}
                    </>
                  )}
                </>
              )}
              {mode === "ssh" && (
                <div className="step-list connection-setup-steps">
                  <Step n={1} title="Enable SSH on this computer">
                    <section className="connection-address-card ssh-readiness">
                      <div>
                        <strong>SSH server</strong>
                        <p className="form-help">
                          {!setup
                            ? "Checking this computer…"
                            : setup.sshListening
                              ? "SSH is accepting connections on port 22. Check that the firewall allows your client."
                              : setup.sshInstalled
                                ? "OpenSSH is installed but is not accepting connections on port 22."
                                : "OpenSSH Server must be installed and enabled on this computer."}
                        </p>
                      </div>
                      <div className="inline-actions">
                        <Button
                          small
                          busy={operation === "ssh-setup"}
                          disabled={!native || !!operation}
                          onClick={() =>
                            void perform("ssh-setup", async () =>
                              setSetup(await api.connectionSetupStatus()),
                            )
                          }
                        >
                          Check again
                        </Button>
                        {setup && !setup.sshListening && (
                          <Button
                            small
                            busy={operation === "ssh-enable"}
                            disabled={!native || !!operation}
                            onClick={() =>
                              void perform("ssh-enable", async () =>
                                setSetup(await api.enableSshServer()),
                              )
                            }
                          >
                            Enable SSH
                          </Button>
                        )}
                      </div>
                      {setup && !setup.sshListening && (
                        <p className="form-help">
                          The system will request administrator permission.{" "}
                          {setup.platform === "macos"
                            ? "If macOS blocks this operation, enable Remote Login in System Settings → General → Sharing."
                            : setup.platform === "windows"
                              ? "Use a Private network profile. Installing OpenSSH may take a few minutes."
                              : "This installs OpenSSH if needed and enables its system service. Your firewall may require a separate SSH rule."}
                        </p>
                      )}
                    </section>
                  </Step>
                  <Step n={2} title="Choose the provider’s SSH login">
                    The detected address and signed-in desktop account are used
                    when the fields are empty; edit them if your SSH login
                    differs.
                    <div className="connection-form-grid connection-actions">
                      <div className="form-field">
                        <label htmlFor="ssh-host">Provider address</label>
                        <input
                          id="ssh-host"
                          className="text-input"
                          value={preferences.sshHost}
                          onBlur={() => checkHost("ssh-host", sshHost, 22)}
                          placeholder={`Leave blank to use ${sshHost || "the detected address"}`}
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
                          value={preferences.sshUser}
                          onBlur={() => {
                            if (
                              /[\s@]/.test(sshUser) ||
                              sshUser.startsWith("-")
                            )
                              reportFieldError(
                                "ssh-user",
                                "Enter the SSH username without spaces or SSH options.",
                              );
                          }}
                          placeholder={`Leave blank to use ${serverUsername || "your account username"}`}
                          onChange={(event) =>
                            updatePreference("sshUser", event.target.value)
                          }
                        />
                      </div>
                    </div>
                    <Disclosure
                      className="connection-details"
                      summary="Ports and optional key file"
                    >
                      <div className="connection-form-grid connection-actions">
                        <div className="form-field">
                          <label htmlFor="ssh-local-port">
                            Client tunnel port
                          </label>
                          <input
                            id="ssh-local-port"
                            type="number"
                            min={1}
                            max={65535}
                            step={1}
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
                            id="ssh-port"
                            type="number"
                            min={1}
                            max={65535}
                            step={1}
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
                                event.target.value,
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
                    n={3}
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
                      <p className="form-help">
                        Enter the SSH login to generate its command.
                      </p>
                    )}
                    Verify the provider’s host-key fingerprint before accepting
                    a first connection. Leave the terminal open; stop the tunnel
                    with Ctrl+C. From outside the LAN, use an SSH address
                    reachable through your VPN or existing remote SSH setup.
                  </Step>
                  <Step
                    n={4}
                    title="Configure the client with the tunnel running"
                  >
                    The client connects to its own loopback address. SSH
                    encrypts the connection to the provider. HTTPS sharing can
                    remain off for this route; no HTTPS port needs to be
                    exposed.
                  </Step>
                </div>
              )}
              {(!network || accessEnabled) && (
                <div className="connection-client-setup">
                  {network && (
                    <ApiKeys
                      native={native}
                      onCopy={onCopy}
                      onError={onError}
                    />
                  )}
                  <h3 className="connection-client-heading">
                    Client instructions
                  </h3>
                  <div className="tabs connection-modes" aria-label="Client">
                    {(
                      [
                        ["opencode", "OpenCode"],
                        ["pi", "Pi agent"],
                        ["other", "Other harnesses"],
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
                    <p className="form-help">
                      Complete the connection setup above to get the client
                      instructions.
                    </p>
                  ) : !profiles.length ? (
                    <Empty
                      icon="layers"
                      title="No API profiles are exposed"
                      action={
                        <Button onClick={onOpenLibrary}>
                          Open model library
                        </Button>
                      }
                    >
                      Create and enable an API profile before connecting a
                      client.
                    </Empty>
                  ) : (
                    <>
                      <div className="form-field connection-profile-picker">
                        <label htmlFor="connection-profile">
                          Example profile
                        </label>
                        <Select
                          id="connection-profile"
                          value={alias}
                          onChange={(event) =>
                            setExampleAlias(event.target.value)
                          }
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
                            <Step
                              n={1}
                              title="Add Llama Deck as a custom provider"
                            >
                              Choose an OpenAI-compatible custom provider and
                              enter these fields. If your OpenCode version uses
                              configuration files, use the configuration in the
                              next step.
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
                                <CopyField
                                  label="Base URL"
                                  value={config.api}
                                  onCopy={onCopy}
                                />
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
                              The ready-made configuration below includes the
                              full profile list and known limits/capabilities.
                              Merge its <code>provider.llama-deck</code> entry
                              into the client’s <code>opencode.json</code>,
                              preserving other providers.{" "}
                              {network && (
                                <>
                                  Then run <code>/connect</code>, choose{" "}
                                  <strong>Other</strong>, enter{" "}
                                  <code>llama-deck</code>, and paste your API
                                  key. This export uses that stored credential.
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
                              Open the model picker or run <code>/models</code>{" "}
                              and select{" "}
                              <strong>
                                Llama Deck → {selected.name || alias}
                              </strong>
                              . Adding a provider alone does not switch an
                              existing conversation’s model.
                            </Step>
                          </div>
                          <p className="form-help">
                            This export uses the stable OpenCode 1.x schema.
                            Preview releases may use a different schema.{" "}
                            <a
                              href="https://opencode.ai/docs/providers/#custom-provider"
                              target="_blank"
                              rel="noreferrer"
                            >
                              Official custom-provider instructions
                            </a>
                          </p>
                          {network && (
                            <Disclosure
                              className="connection-details"
                              summary="Advanced · use an environment variable instead"
                            >
                              <p className="form-help">
                                Start the client with{" "}
                                <code>LLAMA_DECK_API_KEY</code> set. This
                                alternative export references that variable
                                instead of a saved provider credential.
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
                            form. Merge the <code>providers.llama-deck</code>{" "}
                            entry into <code>~/.pi/agent/models.json</code>,
                            preserving other providers.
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
                                <code>LLAMA_DECK_API_KEY</code> to your API key
                                in the process that launches Pi. The exported{" "}
                                <code>apiKey</code> uses{" "}
                                <code>$LLAMA_DECK_API_KEY</code>
                                environment interpolation. Pi resolves it and
                                sends Bearer authentication.
                              </>
                            ) : (
                              <>
                                The exported dummy key <code>local</code> is
                                sufficient for loopback.
                              </>
                            )}
                          </Step>
                          <Step n={3} title="Choose the profile">
                            Run <code>/model</code> to reload the file and
                            select <strong>{selected.name || alias}</strong>.{" "}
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
                            protocol. This includes clients such as DeepSeek
                            Harness when they expose a custom provider form;
                            exact labels depend on the client version.
                            <FieldList>
                              <CopyField
                                label="Base URL"
                                value={config.api}
                                onCopy={onCopy}
                              />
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
                                  {contextFor(selected)?.toLocaleString()}{" "}
                                  tokens
                                </strong>
                                .
                              </>
                            )}
                          </Step>
                          <Step n={3} title="Select it and send a message">
                            The provider loads the requested profile
                            automatically. Configure tools, web search and file
                            access in your client.
                          </Step>
                        </div>
                      )}
                      {harness === "curl" && (
                        <>
                          <p className="form-help">
                            Run this on the client. A successful response
                            confirms that this client can reach inference.{" "}
                            {network && (
                              <>
                                First set <code>LLAMA_DECK_API_KEY</code> to the
                                copied key.{" "}
                                {secure && managedCa && (
                                  <>
                                    Keep the exported{" "}
                                    <code>llama-deck-ca.crt</code> in the
                                    terminal’s current folder; the command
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
                              secure && managedCa,
                            )}
                            onCopy={onCopy}
                          />
                        </>
                      )}
                    </>
                  )}
                </div>
              )}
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
          <Disclosure
            className="connection-troubleshooting"
            summary="Troubleshooting"
          >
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
              <strong>401:</strong> create a new API key or rotate the key used
              by this harness, then update its configuration.
            </p>
            <p>
              <strong>No models:</strong> expose API profiles, refresh the
              client’s catalog, then select one in the conversation.
            </p>
            <p>
              Only inference requests are shared through this connection. Files,
              downloads, settings and provider administration stay private.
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
    <Disclosure
      className="connection-details"
      summary="Client certificate setup"
    >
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
  sshHost: string;
  sshUser: string;
  localPort: string;
  sshPort: string;
  identityFile: string;
}
function readConnectionPreferences(): ConnectionPreferences {
  const defaults: ConnectionPreferences = {
    lanAddress: "",
    sshHost: "",
    sshUser: "",
    localPort: "18082",
    sshPort: "22",
    identityFile: "",
  };
  try {
    const saved: unknown = JSON.parse(
      localStorage.getItem("llama-deck.connections.v1") || "{}",
    );
    if (!saved || typeof saved !== "object") return defaults;
    return Object.fromEntries(
      Object.entries(defaults).map(([key, fallback]) => [
        key,
        typeof (saved as Record<string, unknown>)[key] === "string"
          ? (saved as Record<string, string>)[key]
          : fallback,
      ]),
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
    patch: Partial<Pick<Settings, "apiPort" | "remoteAccess" | "lanAccess">>,
  ) => Promise<void>;
  onClose: () => void;
  onError?: (message: string) => void;
}) {
  const [draft, setDraft] = useState({ ...settings.remoteAccess });
  const remotePort = String(settings.remoteAccess.port);
  const [localPort, setLocalPort] = useState(String(settings.apiPort));
  const [saving, setSaving] = useState(false);
  const [discard, setDiscard] = useState(false);
  const dirtyRemote = JSON.stringify(draft) !== JSON.stringify(settings.remoteAccess);
  const dirtyLocal = localPort !== String(settings.apiPort);
  const dirty = dirtyRemote || dirtyLocal;
  const update = <K extends keyof Settings["remoteAccess"]>(
    key: K,
    value: Settings["remoteAccess"][K],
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
          throw new ConnectionFieldError(
            "local-api-port",
            "The local API port must be a whole number from 1024 to 65535.",
          );
        if (runnerRunning)
          throw new Error(
            "Stop the provider before changing its local API port.",
          );
        patch.apiPort = port;
      }
      if (dirtyRemote) {
        const port = Number(remotePort);
        if (!Number.isInteger(port) || port < 1024 || port > 65535)
          throw new ConnectionFieldError(
            "remote-port",
            "The HTTPS port must be a whole number from 1024 to 65535.",
          );
        if (draft.advertisedHost.trim())
          validateHost("remote-host", draft.advertisedHost.trim(), port);
        const bind = draft.bindAddress.trim();
        const ipv4 =
          /^(\d{1,3}\.){3}\d{1,3}$/.test(bind) &&
          bind.split(".").every((part) => Number(part) <= 255);
        let ipv6 = false;
        try {
          ipv6 = bind.includes(":") && !!new URL(`http://[${bind}]`).hostname;
        } catch {
          /* Invalid IPv6. */
        }
        if (!ipv4 && !ipv6)
          throw new ConnectionFieldError(
            "remote-bind",
            "Enter an IPv4 or IPv6 interface address.",
          );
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
          "Connection controls are unavailable. Reopen this page using the desktop app.",
        );
      onClose();
    } catch (problem) {
      if (problem instanceof ConnectionFieldError)
        reportFieldError(problem.field, problem.message);
      else
        onError?.(problem instanceof Error ? problem.message : String(problem));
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
              validate
              onClick={() => void save()}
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
      title="Connection settings"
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
            validate
            onClick={() => void save()}
          >
            Save changes
          </Button>
        </>
      }
    >
      <div className="stack connection-advanced-form">
        <div className="connection-form-grid">
          <div className="form-field">
            <label htmlFor="local-api-port">Local API port</label>
            <input
              id="local-api-port"
              className="text-input"
              type="number"
              min={1024}
              max={65535}
              value={localPort}
              disabled={runnerRunning}
              onChange={(event) => setLocalPort(event.target.value)}
            />
            <p className="form-help">
              {runnerRunning
                ? "Stop the provider to change this port."
                : "Used by local harnesses and SSH tunnels."}
            </p>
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
              HTTPS interface. 0.0.0.0 listens on all IPv4 interfaces.
            </p>
          </div>
        </div>
        <section className="connection-certificate-fields">
          <h3>Custom TLS certificate</h3>
          <p className="form-help">
            Leave both paths empty to use the app’s certificate. A custom PEM
            chain must cover the public address used by your harness.
          </p>
          <div className="form-field">
            <label htmlFor="remote-cert">Certificate PEM path</label>
            <input
              id="remote-cert"
              className="text-input"
              value={draft.certificatePath}
              onChange={(event) =>
                update("certificatePath", event.target.value)
              }
            />
          </div>
          <div className="form-field">
            <label htmlFor="remote-key">Private key PEM path</label>
            <input
              id="remote-key"
              className="text-input"
              value={draft.privateKeyPath}
              onChange={(event) => update("privateKeyPath", event.target.value)}
            />
          </div>
        </section>
      </div>
    </Modal>
  );
}
