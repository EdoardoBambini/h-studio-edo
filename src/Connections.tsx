import { TailscaleSetup } from "./TailscaleSetup";
import { TailscaleBeforeLoginDialog } from "./TailscaleBeforeLoginDialog";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type {
  Settings,
  ScannedModel,
  LanAccessStatus,
} from "./lib/types";
import {
  CONNECTION_PREFERENCES_KEY,
  CONNECTION_PREFERENCES_CHANGED,
  activeTailscaleAddress,
  discardLoopbackSshHost,
  clearMigratedSshHost,
  migrateTailscaleSshHost,
  updateDetectedSshHost,
  connectionAddresses,
  isVpnAddress,
  networkEndpoint,
  lanEndpoint,
  connectionConfig,
  profileContext,
  sshTunnelCommand,
} from "./lib/connections";
import { api } from "./lib/bridge";
import { ApiKeys } from "./ApiKeys";
import type { ConnectionSetupStatus } from "./lib/types";
import { Icon } from "./icons";
import { Disclosure } from "./Disclosure";
import { reportFieldError } from "./FieldErrors";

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
) {
  try {
    networkEndpoint(host, port);
  } catch {
    throw new ConnectionFieldError(
      field,
      "Enter a hostname or IP without a scheme, port or path.",
    );
  }
}
function checkHost(
  field: string,
  host: string,
  port: number,
) {
  if (!host.trim()) return;
  try {
    validateHost(field, host.trim(), port);
  } catch (error) {
    if (error instanceof ConnectionFieldError)
      reportFieldError(error.field, error.message);
  }
}
type Harness = "opencode" | "pi" | "other" | "curl";
type ClientOs = "mac" | "windows" | "linux";

export function Connections({
  settings,
  library = [],
  lanStatus,
  serverAddresses = [],
  serverUsername,
  preferredAddress,
  native = true,
  busySaving = false,
  runnerRunning = false,
  runtimeSettingsLocked = runnerRunning,
  onSaveLocalPort,
  onSaveConnection,
  onCopy,
  onOpenLibrary,
  onError,
}: {
  settings: Settings;
  library?: ScannedModel[];
  lanStatus?: LanAccessStatus | null;
  serverAddresses?: string[];
  serverUsername?: string;
  preferredAddress?: string;
  native?: boolean;
  busySaving?: boolean;
  runnerRunning?: boolean;
  runtimeSettingsLocked?: boolean;
  onSaveLocalPort?: (port: number) => Promise<void>;
  onSaveConnection?: (
    patch: Partial<Pick<Settings, "apiPort" | "lanAccess" | "sshAccess">>,
  ) => Promise<void>;
  onCopy: (text: string) => void;
  onOpenLibrary: () => void;
  onError?: (message: string) => void;
}) {
  const [mode, setMode] = useState<"local" | "lan" | "ssh">("local");
  const [harness, setHarness] = useState<Harness>("opencode");
  const [exampleAlias, setExampleAlias] = useState("");
  const [clientOs, setClientOs] = useState<ClientOs>("mac");
  const [operation, setOperation] = useState("");
  const [setup, setSetup] = useState<ConnectionSetupStatus | null>(null);
  const [preferences, setPreferences] = useState(readConnectionPreferences);
  const [sshProbeKey, setSshProbeKey] = useState("");
  const sshPort = Number(preferences.sshPort || "22");
  const validSshPort = Number.isInteger(sshPort) && sshPort > 0 && sshPort <= 65535;
  const currentSshProbe = JSON.stringify([preferences.sshHost.trim(), preferences.sshPort || "22"]);
  const setupBusy = useRef(false);
  const operationPending = useRef(false);
  const [setupRequested, setSetupRequested] = useState(false);
  const [confirmTailscaleBoot, setConfirmTailscaleBoot] = useState(false);
  const attemptedSetupState = useRef("");
  const setupEpoch = useRef(0);
  const [setupError, setSetupError] = useState("");
  useEffect(() => {
    if (!native || mode !== "ssh") return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    let polling = false;
    const refresh = async () => {
      clearTimeout(timer);
      if (!active || polling) return;
      polling = true;
      const epoch = setupEpoch.current;
      if (!operationPending.current) {
        try {
          const value = await api.connectionSetupStatus(preferences.sshHost.trim(), validSshPort ? sshPort : 0);
          if (active && epoch === setupEpoch.current) {
            setPreferences(current => updateDetectedSshHost(current, activeTailscaleAddress(value)));
            setSshProbeKey(currentSshProbe);
            setSetup(value); setSetupError("");
          }
        } catch (error) {
          if (active && epoch === setupEpoch.current) setSetupError(String(error));
        }
      }
      polling = false;
      if (active) timer = setTimeout(refresh, 1500);
    };
    const focus = () => { clearTimeout(timer); void refresh(); };
    timer = setTimeout(refresh, 250);
    window.addEventListener("focus", focus);
    return () => { active = false; clearTimeout(timer); window.removeEventListener("focus", focus); };
  }, [native, mode, currentSshProbe]);
  const [advanced, setAdvanced] = useState(false);
  useEffect(() => {
    const reload = () => setPreferences(readConnectionPreferences());
    window.addEventListener(CONNECTION_PREFERENCES_CHANGED, reload);
    return () => window.removeEventListener(CONNECTION_PREFERENCES_CHANGED, reload);
  }, []);
  const updatePreference = (key: keyof ConnectionPreferences, value: string) =>
    setPreferences((previous) => ({ ...previous, [key]: value }));
  useEffect(() => {
    try {
      localStorage.setItem(
        CONNECTION_PREFERENCES_KEY,
        JSON.stringify(preferences),
      );
    } catch {
      /* Optional non-secret client convenience. */
    }
  }, [preferences]);
  const addresses = connectionAddresses(serverAddresses);
  const lanAddresses = addresses.filter((address) => !isVpnAddress(address));
  const selectedLan =
    lanStatus?.running && lanStatus.url
      ? new URL(lanStatus.url).hostname
      : settings.lanAccess.advertisedHost ||
        (preferredAddress && lanAddresses.includes(preferredAddress)
          ? preferredAddress
          : lanAddresses[0] || "");
  const lan = mode === "lan";
  const network = lan;
  const remoteEnabled = settings.sshAccess?.enabled ?? false;
  const accessEnabled = settings.lanAccess.enabled;
  const tailscaleAddress = activeTailscaleAddress(setup);
  const tailscaleConnected = !!tailscaleAddress;
  const tailscaleStartupReady = !settings.runnerBeforeLogin || setup?.tailscaleBeforeLogin !== false;
  const tailscaleReady = tailscaleConnected && tailscaleStartupReady;
  const sshChecked = sshProbeKey === currentSshProbe;
  const sshReady = sshChecked && !!setup?.sshListening && setup.sshTailscaleAllowed !== false;
  const sshNeedsSetup = sshChecked && !!setup && !setup.sshError && validSshPort && sshPort === 22 && (!setup.sshListening || setup.sshTailscaleAllowed === false);
  useEffect(() => {
    if (sshChecked && setup?.sshError) reportFieldError(validSshPort ? "ssh-host" : "ssh-port", setup.sshError);
  }, [sshChecked, setup?.sshError, validSshPort]);
  let targetUrl: string | null = null;
  let targetError = "";
  if (lan) {
    try {
      targetUrl = lanEndpoint(`http://${selectedLan}:${settings.lanAccess.port}/v1`);
    } catch (error) {
      targetError = error instanceof Error ? error.message : String(error);
    }
    if (lanStatus?.error) targetError = lanStatus.error;
  }
  const sshHost = preferences.sshHost.trim() || tailscaleAddress || "";
  const sshUser = preferences.sshUser.trim() || serverUsername || "";
  const sshTarget = sshUser && sshHost ? `${sshUser}@${sshHost}` : "";
  const localPort = Number(preferences.localPort || "18082");
  let sshCommand = "";
  let sshError = "";
  try {
    if (sshChecked && setup?.sshError) throw new Error(setup.sshError);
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
    sshCommand = sshTunnelCommand(settings.sshAccess?.port ?? 8085, sshTarget, {
      localPort,
      sshPort,
      identityFile: preferences.identityFile,
      shell: clientOs === "windows" ? "powershell" : "posix",
    });
  } catch (error) {
    sshError = error instanceof Error ? error.message : "Check the SSH fields.";
  }
  const connectionError = lan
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
    mode,
    targetUrl || "http://192.168.1.1:8083/v1",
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
    if (operationPending.current) return;
    operationPending.current = true;
    ++setupEpoch.current;
    setOperation(name);
    try {
      await action();
    } catch (error) {
      if (error instanceof ConnectionFieldError)
        reportFieldError(error.field, error.message);
      else onError?.(error instanceof Error ? error.message : String(error));
    } finally {
      operationPending.current = false;
      ++setupEpoch.current;
      setOperation("");
    }
  };
  const setupTailscale = async () => {
    if (setupBusy.current || operationPending.current) return;
    setupBusy.current = true;
    operationPending.current = true;
    ++setupEpoch.current;
    setOperation("tailscale");
    const previousAddress = setup?.tailscaleIp;
    try {
      const value = await api.setupTailscale();
      setSshProbeKey("");
      migrateTailscaleSshHost(previousAddress, value.tailscaleIp);
      setPreferences(current => clearMigratedSshHost(current, previousAddress, value.tailscaleIp));
      attemptedSetupState.current = `${value.tailscaleInstalled}:${value.tailscaleState}`;
      setSetup(previous => ({...value, sshInstalled: previous?.sshInstalled ?? false, sshListening: previous?.sshListening ?? false, sshTailscaleAllowed: previous?.sshTailscaleAllowed ?? null}));
      setSetupError("");
    } catch (error) {
      setSetupRequested(false);
      onError?.(error instanceof Error ? error.message : String(error));
    } finally {
      setupBusy.current = false;
      operationPending.current = false;
      ++setupEpoch.current;
      setOperation("");
    }
  };
  const setupState = setup ? `${setup.tailscaleInstalled}:${setup.tailscaleState}` : "";
  useEffect(() => {
    if (tailscaleConnected && tailscaleStartupReady) { setSetupRequested(false); return; }
    if (setupRequested && setupState && !operation && attemptedSetupState.current !== setupState) {
      attemptedSetupState.current = setupState;
      void setupTailscale();
    }
  }, [setupRequested, setupState, tailscaleConnected, tailscaleStartupReady, operation]);
  const clientSettingsStep = mode === "ssh" ? 5 : lan ? 3 : 1;
  const instructionStep = (number: number) =>
    clientSettingsStep ? `${clientSettingsStep}.${number}` : number;
  const contextFor = (profile: (typeof profiles)[number]) =>
    profileContext(profile, settings.contextSize, library);
  const keyHelp = network
    ? "Paste a key created in API keys. Existing keys cannot be revealed; rotate a key if you need a new copy."
    : "Enter local if a key is required. No API key is needed for this loopback endpoint.";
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
            title="How to connect from"
            className="connection-guide"
            icon="plug"
            action={
              <Button small icon="settings" onClick={() => setAdvanced(true)}>
                Advanced settings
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
                    ["local", "This computer", "Local endpoint"],
                    ["lan", "Same network", "HTTP over LAN"],
                    ["ssh", "Anywhere", "Encrypted SSH over Tailscale"],
                  ] as const
                ).map(([id, label, description]) => {
                  const selected = mode === id;
                  return (
                    <button
                      key={id}
                      className={`connection-choice ${
                        selected ? "selected" : ""
                      }`}
                      aria-pressed={selected}
                      onClick={() => setMode(id)}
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
              {lan && (
                <>
                  <div className="connection-access-control">
                    <div>
                      <strong>Allow LAN connections</strong>
                      <p>Share inference on this network over HTTP with an API key. Use a trusted network.</p>
                    </div>
                    <Switch label="Allow LAN connections" checked={accessEnabled}
                      onChange={() => void perform("lan", async () => {
                        await onSaveConnection?.({lanAccess: {...settings.lanAccess, enabled: !settings.lanAccess.enabled, bindAddress: settings.lanAccess.bindAddress || "0.0.0.0"}});
                      })}
                      disabled={!native || busySaving || !!operation || !onSaveConnection}
                      disabledReason={!native ? "Open the desktop app to change connection settings." : "A connection change is in progress."}/>
                  </div>
                  {accessEnabled && <div className="step-list connection-setup-steps">
                    <Step n={1} title="Set the LAN address and port">
                      <AddressFields host={settings.lanAccess.advertisedHost} port={settings.lanAccess.port}
                        fallback={selectedLan} addresses={lanAddresses} disabled={!native} saving={busySaving} onError={onError}
                        onSave={async (host, port) => { await onSaveConnection?.({lanAccess: {...settings.lanAccess, advertisedHost: host, port}}); }}/>
                      <p className="form-help">Keep this port out of router port-forwarding rules.</p>
                    </Step>
                    <Step n={2} title="Create or copy an API key">
                      <ApiKeys scope="lan" native={native} onCopy={onCopy} onError={onError} embedded/>
                    </Step>
                  </div>}
                </>
              )}
              {mode === "ssh" && <div className="connection-access-control">
                <div><strong>Allow remote connections</strong><p>Connect a harness through SSH and Tailscale.</p></div>
                <Switch label="Allow remote connections" checked={remoteEnabled}
                  onChange={() => void perform("remote", async () => { await onSaveConnection?.({sshAccess: {...settings.sshAccess, port: settings.sshAccess?.port ?? 8085, enabled: !remoteEnabled}}); })}
                  disabled={!native || busySaving || !!operation || !onSaveConnection}
                  disabledReason={!native ? "Open the desktop app to change connection settings." : "A connection change is in progress."}/>
              </div>}
              {mode === "ssh" && remoteEnabled && (
                <div className="step-list connection-setup-steps">
                  <Step n={1} title="Connect this computer to Tailscale">
                    <TailscaleSetup setup={setup ? {...setup, tailscaleIp: tailscaleAddress} : null} beforeLogin={settings.runnerBeforeLogin} busy={operation === "tailscale"} pending={setupRequested}
                      disabled={!native || !!operation} onSetup={() => { if (setup?.platform === "macos" && !tailscaleStartupReady) setConfirmTailscaleBoot(true); else { setSetupRequested(true); void setupTailscale(); } }}/>
                    {setupError && <p className="form-help">Unable to check the connection. Retrying…</p>}
                  </Step>
                  {tailscaleReady && <>
                  <Step n={2} title="Set up SSH over Tailscale">
                    <p className="form-help">The Tailscale address and signed-in desktop account are used when the fields are empty.</p>
                    <div className="connection-form-grid connection-actions">
                      <div className="form-field">
                        <label htmlFor="ssh-host">Provider address</label>
                        <input
                          id="ssh-host"
                          className="text-input"
                          value={preferences.sshHost}
                          onBlur={() => checkHost("ssh-host", sshHost, sshPort)}
                          placeholder={`Leave blank to use ${tailscaleAddress || "the Tailscale address"}`}
                          onChange={(event) =>
                            updatePreference("sshHost", event.target.value)
                          }
                        />
                        {sshChecked && validSshPort && setup?.sshError && !!preferences.sshHost && <Button small onClick={() => updatePreference("sshHost", "")}>Use detected address</Button>}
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
                    <section className="connection-address-card ssh-readiness">
                      <div>
                        <strong>SSH server</strong>
                        <p className="form-help">
                          {!setup || !sshChecked
                            ? "Checking the SSH address and port…"
                            : setup.sshError
                              ? "Check the SSH address and port."
                              : setup.sshListening
                              ? setup.sshTailscaleAllowed === false
                                ? "SSH is running. Allow connections through the Tailscale adapter."
                                : setup.sshMode === "tailscale"
                                  ? "Using the existing Tailscale SSH service. Your tailnet policy controls sign-in and forwarding."
                                  : "Using the existing SSH server at this computer’s Tailscale address. Its authentication and network permissions stay unchanged."
                              : sshPort !== 22
                                ? `No SSH server was detected on port ${sshPort}. Check its configuration, or use port 22 for setup.`
                                : setup.platform === "windows"
                                ? "Set up OpenSSH with access through the Tailscale adapter."
                                : setup.sshSetupSupported === false
                                  ? "Tailscale SSH needs the system Tailscale daemon. Set it up with Provider before login, or use an existing SSH server configured for Tailscale."
                                  : "Enable Tailscale’s SSH service for access from your tailnet only."}
                        </p>
                      </div>
                      {sshNeedsSetup && setup?.sshSetupSupported !== false && <div className="inline-actions">
                          <Button
                            small
                            busy={operation === "ssh-enable"}
                            disabled={!native || !!operation}
                            onClick={() =>
                              void perform("ssh-enable", async () =>
                                setSetup(await api.enableSshServer(preferences.sshHost.trim(), sshPort)),
                              )
                            }
                          >
                            {setup?.sshListening ? "Allow SSH over Tailscale" : setup?.platform === "windows" ? "Enable SSH over Tailscale" : "Enable Tailscale SSH"}
                          </Button>
                      </div>}
                      {sshNeedsSetup && setup?.sshSetupSupported !== false && (
                        <p className="form-help">
                          {setup?.platform === "windows"
                            ? "Installing OpenSSH may take a few minutes and requires administrator permission. Existing SSH and firewall settings are preserved."
                            : "Uses Tailscale sign-in and SSH access rules. Administrator permission is requested only if required. Existing system SSH settings are preserved."}
                        </p>
                      )}
                    </section>
                  </Step>
                  {sshReady && <>
                  <Step n={3} title="Choose client tunnel settings">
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
                    n={4}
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
                    <p className="form-help">
                      Verify the provider’s host-key fingerprint before
                      accepting a first connection. Leave the terminal open;
                      stop the tunnel with Ctrl+C. Keep Tailscale connected on both computers. No router port forwarding is needed.
                    </p>
                  </Step>
                  </>}
                  </>}
                </div>
              )}
              {(mode === "local" || (lan && accessEnabled) || (mode === "ssh" && remoteEnabled && tailscaleReady && sshReady)) && (
                <div className="connection-client-setup">
                  <Step
                    n={clientSettingsStep}
                    title="Use these settings on the client"
                  >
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
                                n={instructionStep(1)}
                                title="Add hStudio as a custom provider"
                              >
                                Choose an OpenAI-compatible custom provider and
                                enter these fields. If your OpenCode version
                                uses configuration files, use the configuration
                                in the next step.
                                <FieldList>
                                  <CopyField
                                    label="Provider ID"
                                    value="h-studio"
                                    onCopy={onCopy}
                                  />
                                  <CopyField
                                    label="Provider name"
                                    value="hStudio"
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
                                n={instructionStep(2)}
                                title="Include context and reasoning metadata"
                              >
                                The ready-made configuration below includes the
                                full profile list and known limits/capabilities.
                                Merge its <code>provider.h-studio</code> entry
                                into the client’s <code>opencode.json</code>,
                                preserving other providers.{" "}
                                {network && (
                                  <>
                                    Then run <code>/connect</code>, choose{" "}
                                    <strong>Other</strong>, enter{" "}
                                    <code>h-studio</code>, and paste your API
                                    key. This export uses that stored
                                    credential.
                                  </>
                                )}
                                <Config
                                  text={config.opencodeStoredKey}
                                  onCopy={onCopy}
                                  title="OpenCode 1.x · ready-made configuration"
                                />
                              </Step>
                              <Step
                                n={instructionStep(3)}
                                title="Select the profile in your conversation"
                              >
                                Open the model picker or run{" "}
                                <code>/models</code> and select{" "}
                                <strong>
                                  hStudio → {selected.name || alias}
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
                                  <code>H_STUDIO_API_KEY</code> set. This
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
                              n={instructionStep(1)}
                              title="Save the generated model configuration"
                            >
                              Pi uses a configuration file rather than a
                              provider form. Merge the{" "}
                              <code>providers.h-studio</code> entry into{" "}
                              <code>~/.pi/agent/models.json</code>, preserving
                              other providers.
                              <Config
                                text={config.pi}
                                onCopy={onCopy}
                                title="Pi · models.json"
                              />
                            </Step>
                            <Step
                              n={instructionStep(2)}
                              title="Set the credential"
                            >
                              {network ? (
                                <>
                                  Set an environment variable named{" "}
                                  <code>H_STUDIO_API_KEY</code> to your API
                                  key in the process that launches Pi. The
                                  exported <code>apiKey</code> uses{" "}
                                  <code>$H_STUDIO_API_KEY</code>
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
                            <Step
                              n={instructionStep(3)}
                              title="Choose the profile"
                            >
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
                              n={instructionStep(1)}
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
                            <Step
                              n={instructionStep(2)}
                              title="Discover the model catalog"
                            >
                              Use the client’s fetch/refresh-models action if
                              available. Otherwise add the profile IDs listed
                              here manually using their API profile IDs.{" "}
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
                            <Step
                              n={instructionStep(3)}
                              title="Select it and send a message"
                            >
                              The provider loads the requested profile
                              automatically. Configure tools, web search and
                              file access in your client.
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
                                  First set <code>H_STUDIO_API_KEY</code> to
                                  the copied key.{" "}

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
                              )}
                              onCopy={onCopy}
                            />
                          </>
                        )}
                      </>
                    )}
                  </Step>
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
                        className="icon-button copy-control"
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
              <strong>SSH login failed:</strong> check the selected account and both devices’ Tailscale connection. Tailscale SSH uses your tailnet’s SSH access rules; OpenSSH uses this computer’s account password or authorized SSH keys.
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
      {confirmTailscaleBoot && <TailscaleBeforeLoginDialog onClose={() => setConfirmTailscaleBoot(false)}
        onContinue={() => { setConfirmTailscaleBoot(false); setSetupRequested(true); void setupTailscale(); }}/>}
      {advanced && (
        <AdvancedConnections
          settings={settings}
          runnerRunning={runtimeSettingsLocked}
          busy={busySaving || !!operation}
          native={native}
          onSaveLocalPort={onSaveLocalPort}
          onSaveConnection={onSaveConnection}
          onError={onError}
          onClose={() => setAdvanced(false)}
        />
      )}
    </>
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
            className="icon-button copy-control"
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
        className="code-copy copy-control"
        aria-label="Copy configuration"
        onClick={() => onCopy(text)}
      >
        <Icon name="copy" />
      </button>
      <pre className="code-block">{text}</pre>
    </div>
  );
}
function AddressFields({
  host,
  port,
  fallback,
  addresses,
  disabled,
  saving,
  onSave,
  onError,
}: {
  host: string;
  port: number;
  fallback: string;
  addresses: string[];
  disabled: boolean;
  saving: boolean;
  onSave: (host: string, port: number) => Promise<void>;
  onError?: (message: string) => void;
}) {
  const [draft, setDraft] = useState({ host, port: String(port) });
  const stored = useRef({ host, port: String(port) });
  const flight = useRef(false);
  const failed = useRef("");
  const mounted = useRef(true);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef({
    draft,
    host,
    port,
    saving,
    disabled,
    onSave,
    onError,
    addresses,
  });
  latest.current = {
    draft,
    host,
    port,
    saving,
    disabled,
    onSave,
    onError,
    addresses,
  };
  const attempt = useRef<(report?: boolean) => Promise<void>>(async () => {});
  attempt.current = async (report = false) => {
    const next = latest.current;
    const value = next.draft;
    const fingerprint = JSON.stringify(value);
    if (
      next.disabled ||
      next.saving ||
      flight.current ||
      failed.current === fingerprint
    )
      return;
    const number = Number(value.port),
      name = value.host.trim();
    if (name === next.host && number === next.port) return;
    try {
      if (!Number.isInteger(number) || number < 1024 || number > 65535)
        throw new ConnectionFieldError(
          "lan-port",
          "Enter a whole port number from 1024 to 65535.",
        );
      if (name)
        validateHost("lan-host", name, number);
      if (name && !next.addresses.includes(name))
        throw new ConnectionFieldError(
          "lan-host",
          "Use an IP assigned to this computer’s local network.",
        );
    } catch (error) {
      if (report && error instanceof ConnectionFieldError)
        reportFieldError(error.field, error.message);
      return;
    }
    flight.current = true;
    try {
      await next.onSave(name, number);
    } catch (error) {
      failed.current = fingerprint;
      next.onError?.(error instanceof Error ? error.message : String(error));
    } finally {
      flight.current = false;
      if (JSON.stringify(latest.current.draft) !== fingerprint) {
        if (mounted.current)
          timer.current = setTimeout(() => void attempt.current(), 600);
        else {
          latest.current.saving = false;
          void attempt.current();
        }
      }
    }
  };
  useEffect(() => {
    const previous = stored.current;
    stored.current = { host, port: String(port) };
    setDraft((value) =>
      value.host === previous.host && value.port === previous.port
        ? stored.current
        : value,
    );
  }, [host, port]);
  useEffect(() => {
    if (!disabled && !saving)
      timer.current = setTimeout(() => void attempt.current(), 600);
    return () => clearTimeout(timer.current);
  }, [draft.host, draft.port, host, port, disabled, saving]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(timer.current);
      void attempt.current();
    };
  }, []);
  const change = (key: "host" | "port", value: string) => {
    failed.current = "";
    setDraft((previous) => ({ ...previous, [key]: value }));
  };
  const blur = () => {
    clearTimeout(timer.current);
    void attempt.current(true);
  };
  return (
    <div className="connection-address-fields">
      <div className="form-field">
        <label htmlFor="lan-host">
          Local IP
        </label>
        <input
          id="lan-host"
          className="text-input"
          value={draft.host}
          disabled={disabled}
          placeholder={`Leave blank to use ${fallback || "the detected LAN IP"}`}
          onChange={(event) => change("host", event.target.value)}
          onBlur={blur}
        />
      </div>
      <div className="form-field">
        <label htmlFor="lan-port">Port</label>
        <input
          id="lan-port"
          className="text-input"
          type="number"
          min={1024}
          max={65535}
          value={draft.port}
          disabled={disabled}
          onChange={(event) => change("port", event.target.value)}
          onBlur={blur}
        />
      </div>
    </div>
  );
}

function Step({
  n,
  title,
  children,
}: {
  n?: number | string;
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="step-row">
      {n !== undefined && <span className="step-number">{n}</span>}
      <div className="step-copy">
        <h3>{title}</h3>
        <div className="connection-step-body">{children}</div>
      </div>
    </div>
  );
}

interface ConnectionPreferences {
  sshHost: string;
  sshUser: string;
  localPort: string;
  sshPort: string;
  identityFile: string;
  detectedTailscaleHost: string;
}
function readConnectionPreferences(): ConnectionPreferences {
  const defaults: ConnectionPreferences = {
    sshHost: "",
    sshUser: "",
    localPort: "18082",
    sshPort: "22",
    identityFile: "",
    detectedTailscaleHost: "",
  };
  try {
    const saved: unknown = JSON.parse(
      localStorage.getItem(CONNECTION_PREFERENCES_KEY) || "{}",
    );
    if (!saved || typeof saved !== "object") return defaults;
    return discardLoopbackSshHost(Object.fromEntries(
      Object.entries(defaults).map(([key, fallback]) => [
        key,
        typeof (saved as Record<string, unknown>)[key] === "string"
          ? (saved as Record<string, string>)[key]
          : fallback,
      ]),
    ) as unknown as ConnectionPreferences);
  } catch {
    return defaults;
  }
}

function AdvancedConnections({settings, runnerRunning, busy, native, onSaveLocalPort, onSaveConnection, onClose, onError}: {
  settings: Settings;
  runnerRunning: boolean;
  busy: boolean;
  native: boolean;
  onSaveLocalPort?: (port: number) => Promise<void>;
  onSaveConnection?: (patch: Partial<Pick<Settings, "apiPort" | "lanAccess" | "sshAccess">>) => Promise<void>;
  onClose: () => void;
  onError?: (message: string) => void;
}) {
  const [localPort, setLocalPort] = useState(String(settings.apiPort));
  const [bind, setBind] = useState(settings.lanAccess.bindAddress);
  const [remotePort, setRemotePort] = useState(String(settings.sshAccess?.port ?? 8085));
  const [saving, setSaving] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const dirty = localPort !== String(settings.apiPort) || bind !== settings.lanAccess.bindAddress || remotePort !== String(settings.sshAccess?.port ?? 8085);
  const save = async () => {
    setSaving(true);
    try {
      const port = Number(localPort);
      if (!Number.isInteger(port) || port < 1024 || port > 65535)
        throw new ConnectionFieldError("local-api-port", "Enter a whole port number from 1024 to 65535.");
      if (port !== settings.apiPort && runnerRunning)
        throw new ConnectionFieldError("local-api-port", "Stop the provider before changing this port.");
      const address = bind.trim();
      if (address !== "0.0.0.0" && !connectionAddresses([address]).some(value => !isVpnAddress(value)))
        throw new ConnectionFieldError("lan-bind", "Use 0.0.0.0 or a private LAN IPv4 address.");
      const patch: Partial<Pick<Settings, "apiPort" | "lanAccess" | "sshAccess">> = {};
      const tunnelPort = Number(remotePort);
      if (!Number.isInteger(tunnelPort) || tunnelPort < 1024 || tunnelPort > 65535 || [port, settings.lanAccess.port, settings.remoteChat.port].includes(tunnelPort))
        throw new ConnectionFieldError("remote-api-port", "Enter a port from 1024 to 65535, different from the other provider ports.");
      if (tunnelPort !== (settings.sshAccess?.port ?? 8085)) patch.sshAccess = {...settings.sshAccess, enabled: settings.sshAccess?.enabled ?? false, port:tunnelPort};
      if (port !== settings.apiPort) patch.apiPort = port;
      if (address !== settings.lanAccess.bindAddress) patch.lanAccess = {...settings.lanAccess, bindAddress: address};
      if (onSaveConnection) await onSaveConnection(patch);
      else if (patch.apiPort !== undefined && !patch.lanAccess && !patch.sshAccess && onSaveLocalPort) await onSaveLocalPort(patch.apiPort);
      else throw new Error("Connection controls are unavailable. Open the desktop app.");
      onClose();
    } catch (error) {
      setConfirmDiscard(false);
      if (error instanceof ConnectionFieldError) reportFieldError(error.field, error.message);
      else onError?.(error instanceof Error ? error.message : String(error));
    } finally { setSaving(false); }
  };
  if (confirmDiscard) return <Modal title="Unsaved advanced settings changes" onClose={() => setConfirmDiscard(false)}
    description="Save these changes or discard them before leaving." footer={<>
      <Button onClick={() => setConfirmDiscard(false)}>Keep editing</Button>
      <Button onClick={onClose}>Discard changes</Button>
      <Button disabled={!native || busy || saving} busy={saving} validate onClick={() => void save()}>Save changes</Button>
    </>}/>;
  return <Modal title="Advanced settings" onClose={() => { if (!saving) { if (dirty) setConfirmDiscard(true); else onClose(); } }} footer={<>
    <Button disabled={saving} onClick={onClose}>Cancel</Button>
    <Button disabled={!native || !dirty || busy || saving} busy={saving} validate onClick={() => void save()}>Save changes</Button>
  </>}>
    <div className="connection-form-grid connection-advanced-form">
      <div className="form-field">
        <label htmlFor="local-api-port">Local API port</label>
        <ControlHint reason={runnerRunning ? "Stop the provider before changing this port." : ""}>
        <input id="local-api-port" className="text-input" type="number" min={1024} max={65535} value={localPort}
          disabled={runnerRunning} onChange={event => setLocalPort(event.target.value)}/>
        </ControlHint>
        <p className="form-help">{runnerRunning ? "Stop the provider to change this port." : "Used by harnesses on this computer."}</p>
      </div>
      <div className="form-field">
        <label htmlFor="lan-bind">LAN listen interface</label>
        <input id="lan-bind" className="text-input" value={bind} onChange={event => setBind(event.target.value)}/>
        <p className="form-help">0.0.0.0 uses the detected private LAN interface. Only private LAN clients are accepted.</p>
      </div>
      <div className="form-field">
        <label htmlFor="remote-api-port">Remote tunnel endpoint port</label>
        <input id="remote-api-port" className="text-input" type="number" min={1024} max={65535} value={remotePort} onChange={event => setRemotePort(event.target.value)}/>
        <p className="form-help">Loopback only. The generated SSH command forwards this protected endpoint.</p>
      </div>
    </div>
  </Modal>;
}
