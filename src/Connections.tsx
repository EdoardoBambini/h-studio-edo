import { useState, type ReactNode } from "react";
import type {
  Settings,
  ScannedModel,
  RemoteAccessStatus,
  LanAccessStatus,
  RemoteHealthCheck,
} from "./lib/types";
import {
  connectionConfig,
  connectionHealthChecks,
  connectionHealthPassed,
  profileContext,
  sshTunnelCommand,
  type ConnectionMode,
} from "./lib/connections";
import { Icon } from "./icons";
import { Badge, Button, Empty, Notice, PageHeading, Panel, Select } from "./ui";
import "./connections.css";

type Harness = "opencode" | "pi" | "other" | "curl";
type ClientOs = "mac" | "windows" | "linux";
const origin = (host: string, port: number) =>
  `https://${
    host.includes(":") && !host.startsWith("[") ? `[${host}]` : host
  }:${port}`;

export function Connections({
  settings,
  library = [],
  remoteStatus,
  health,
  hostname,
  onCopy,
  onOpenSettings,
  onOpenLibrary,
  onCheckAccess,
  onExportCa,
  checkingAccess = false,
}: {
  settings: Settings;
  library?: ScannedModel[];
  remoteStatus: RemoteAccessStatus | null;
  health?: RemoteHealthCheck;
  /** Retained only for callers from an older desktop build. HTTP sharing is removed. */
  lanStatus?: LanAccessStatus | null;
  hostname?: string;
  onCopy: (text: string) => void;
  onOpenSettings: () => void;
  onOpenLibrary: () => void;
  onCheckAccess?: () => void;
  onExportCa?: () => void;
  checkingAccess?: boolean;
}) {
  const [mode, setMode] = useState<ConnectionMode>("local");
  const [harness, setHarness] = useState<Harness>("opencode");
  const [exampleAlias, setExampleAlias] = useState("");
  const [clientOs, setClientOs] = useState<ClientOs>("mac");
  const [sshDestination, setSshDestination] = useState("");
  const remoteUrl =
    remoteStatus?.url ||
    (settings.remoteAccess.advertisedHost
      ? origin(settings.remoteAccess.advertisedHost, settings.remoteAccess.port)
      : null);
  const config = connectionConfig(
    settings.apiPort,
    settings.modelProfiles,
    settings.contextSize,
    mode,
    remoteUrl,
    null,
    library
  );
  const profiles = config.profiles;
  const selected =
    profiles.find((profile) => profile.apiAlias === exampleAlias) ||
    profiles[0];
  const alias = selected?.apiAlias || "";
  const secure = mode === "direct";
  const configured = !secure || !!(settings.remoteAccess.enabled && remoteUrl);
  const managedCa = !settings.remoteAccess.certificatePath;
  const sshTarget =
    sshDestination.trim() ||
    `user@${
      hostname ? hostname.replace(/\.local$/, "") + ".local" : "server.local"
    }`;
  let sshCommand = "";
  try {
    sshCommand = sshTunnelCommand(settings.apiPort, sshTarget);
  } catch {
    /* Field error is shown inline. */
  }
  const contextFor = (profile: typeof profiles[number]) =>
    profileContext(profile, settings.contextSize, library);
  const keyHelp = secure
    ? "Copy the API key from Settings → API credentials and TLS trust. Store it in the client, never in a project repository."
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
        title="Connections"
        description="Choose where the client runs, then copy its connection settings."
      />
      <div className="connections-layout">
        <div className="stack">
          <Panel title="1. Choose a connection" icon="plug">
            <div className="panel-body">
              <div
                className="connection-choice-grid"
                role="group"
                aria-label="Connection method"
              >
                {(
                  [
                    ["local", "This computer", "No network setup"],
                    [
                      "direct",
                      "Another computer",
                      "HTTPS + API key · LAN or VPN",
                    ],
                    ["ssh", "SSH tunnel", "Alternative when SSH is available"],
                  ] as const
                ).map(([id, label, description]) => (
                  <button
                    key={id}
                    className={`connection-choice ${
                      mode === id ? "selected" : ""
                    }`}
                    aria-pressed={mode === id}
                    onClick={() => setMode(id)}
                  >
                    <strong>{label}</strong>
                    <span>{description}</span>
                  </button>
                ))}
              </div>
              {mode === "local" && (
                <p className="form-help">
                  Use this endpoint for an app running on the same computer as
                  Llama Deck. It is never advertised to other devices.
                </p>
              )}
              {secure && (
                <>
                  <div className="connection-security-state">
                    <Icon name="shield" />
                    <span>Encrypted connection · API key required</span>
                    <Badge tone={remoteStatus?.running ? "success" : "neutral"}>
                      {remoteStatus?.running
                        ? "Listener running"
                        : "Not running"}
                    </Badge>
                  </div>
                  <div className="step-list connection-setup-steps">
                    <Step
                      n={1}
                      title="Enable secure access on the runner computer"
                    >
                      Open{" "}
                      <strong>
                        Settings → Secure access from another computer
                      </strong>{" "}
                      and turn on <strong>Allow secure connections</strong>. In{" "}
                      <strong>Address clients will use</strong>, enter the
                      runner’s reserved LAN address or VPN hostname. Save, then
                      start the runner.
                      <div className="inline-actions connection-actions">
                        <Button small onClick={onOpenSettings}>
                          Open secure access settings
                        </Button>
                        {onCheckAccess && (
                          <Button
                            small
                            icon="refresh"
                            busy={checkingAccess}
                            disabled={!remoteStatus?.running}
                            disabledReason="Start the runner with secure access enabled first."
                            onClick={onCheckAccess}
                          >
                            Check listener
                          </Button>
                        )}
                      </div>
                      {remoteStatus?.running && health && !checkingAccess && (
                        <ConnectionHealth health={health} />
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
                          Llama Deck creates a certificate authority for this
                          installation. Export its public CA certificate from{" "}
                          <strong>
                            Settings → API credentials and TLS trust
                          </strong>
                          , transfer it to the client over a trusted channel,
                          and save it as <code>llama-deck-ca.crt</code>. The API
                          key and private keys are separate; only the public CA
                          is needed here.
                          <div className="inline-actions connection-actions">
                            {onExportCa && (
                              <Button
                                small
                                icon="download"
                                disabled={!remoteStatus?.caCertificate}
                                disabledReason="Save secure access settings and start the runner to generate its CA."
                                onClick={onExportCa}
                              >
                                Export public CA certificate
                              </Button>
                            )}
                            <Button
                              small
                              icon="copy"
                              disabled={!remoteStatus?.caCertificate}
                              disabledReason="Start secure access to generate its CA."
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
                        </>
                      ) : (
                        <>
                          The supplied certificate must cover{" "}
                          <strong>
                            {settings.remoteAccess.advertisedHost ||
                              "the client hostname"}
                          </strong>
                          . A publicly trusted certificate needs no import. For
                          a private CA, import that CA into the client’s trust
                          store and runtime.
                        </>
                      )}
                    </Step>
                    <Step n={3} title="Connect the client below">
                      Use the HTTPS URL, the API key and one of the exposed
                      profile IDs. The listener check verifies this runner’s
                      TLS, authentication and inference. Reachability and
                      certificate trust on another device must be checked from
                      that device.
                    </Step>
                  </div>
                  <details className="connection-details">
                    <summary>Connect from outside the home network</summary>
                    <p className="form-help">
                      Use a private VPN on the runner and client, then use the
                      runner’s VPN address in{" "}
                      <strong>Address clients will use</strong>. This avoids
                      public port forwarding. HTTPS and the API key remain
                      required, even over the VPN.
                    </p>
                    <p className="form-help">
                      <a
                        href="https://tailscale.com/kb/1017/install"
                        target="_blank"
                        rel="noreferrer"
                      >
                        Tailscale setup
                      </a>{" "}
                      offers a guided route;{" "}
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
                      can use infrastructure you manage. Llama Deck does not
                      install a VPN, require a paid relay, or change your
                      router.
                    </p>
                    <p className="form-help">
                      Direct internet access is an advanced alternative: arrange
                      a reachable hostname, forward only the HTTPS port, and
                      allow that port through the host firewall. A private VPN
                      is preferable for personal use.
                    </p>
                  </details>
                  {!configured && (
                    <Notice>
                      HTTPS is not configured. In Settings, turn on Allow secure
                      connections and set Address clients will use, then save
                      and start the runner. The example URL below is a
                      placeholder.
                    </Notice>
                  )}
                  {remoteStatus?.error && (
                    <Notice tone="warning">{remoteStatus.error}</Notice>
                  )}
                </>
              )}
              {mode === "ssh" && (
                <div className="step-list connection-setup-steps">
                  <Step n={1} title="Use an existing SSH connection">
                    SSH must already be enabled on the runner computer. On the
                    client, enter the SSH destination you normally use. Verify
                    the server fingerprint against the runner before accepting a
                    first connection.
                    <div className="form-field connection-actions">
                      <label htmlFor="ssh-destination">SSH destination</label>
                      <input
                        id="ssh-destination"
                        className="text-input"
                        value={sshDestination}
                        placeholder={sshTarget}
                        onChange={(event) =>
                          setSshDestination(event.target.value)
                        }
                      />
                    </div>
                  </Step>
                  <Step n={2} title="Open the encrypted tunnel on the client">
                    {sshCommand ? (
                      <Code text={sshCommand} onCopy={onCopy} />
                    ) : (
                      <Notice tone="warning">
                        Enter a valid SSH destination.
                      </Notice>
                    )}
                    Keep this terminal open. The listening port is explicitly
                    limited to the client’s loopback interface. Stop the tunnel
                    with Ctrl+C. From outside your LAN, SSH also needs a
                    reachable address, usually through a private VPN.
                  </Step>
                  <Step n={3} title="Use the client-side URL below">
                    The harness uses HTTP only on its own loopback interface.
                    SSH encrypts the path between computers. Allow secure
                    connections can remain off.
                  </Step>
                </div>
              )}
              <CopyField
                label="Base URL · include /v1"
                value={config.api}
                onCopy={onCopy}
                prominent
              />
            </div>
          </Panel>
          <Panel
            title="2. Connect your client"
            icon="terminal"
            subtitle="All exports include every enabled API profile and its known model capabilities."
          >
            <div className="panel-body">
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
              {!profiles.length ? (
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
                          In a version with a custom-provider form, choose an
                          OpenAI-compatible provider and use these fields. Add
                          the model rows from the catalog.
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
                          The ready-made configuration below includes the full
                          profile list and known limits/capabilities. Merge its{" "}
                          <code>provider.llama-deck</code> entry into the
                          client’s <code>opencode.json</code>, preserving other
                          providers.{" "}
                          {secure && (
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
                      {secure && (
                        <details className="connection-details">
                          <summary>
                            Advanced · use an environment variable instead
                          </summary>
                          <p className="form-help">
                            Start the client with{" "}
                            <code>LLAMA_DECK_API_KEY</code> set. This
                            alternative export references that variable instead
                            of a saved provider credential.
                          </p>
                          <Code text={config.opencode} onCopy={onCopy} />
                        </details>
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
                        {secure ? (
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
                        manually. A GGUF filename is not an API profile ID.{" "}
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
                        The runner loads the requested profile automatically.
                        Tools, web search and file access are provided by the
                        client; enabling an API endpoint does not add them to
                        every external harness.
                      </Step>
                    </div>
                  )}
                  {harness === "curl" && (
                    <>
                      <p className="form-help">
                        Run this on the client. A successful response confirms
                        that this client can reach inference.{" "}
                        {secure && (
                          <>
                            First set <code>LLAMA_DECK_API_KEY</code> to the
                            copied key.{" "}
                            {managedCa && (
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
                          managedCa
                        )}
                        onCopy={onCopy}
                      />
                    </>
                  )}
                  {secure && (
                    <Button small icon="shield" onClick={onOpenSettings}>
                      Copy credentials in Settings
                    </Button>
                  )}
                </>
              )}
            </div>
          </Panel>
        </div>
        <div className="stack">
          <Panel
            title="API profile catalog"
            icon="layers"
            subtitle="Clients request these IDs. Profiles load on demand."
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
          <Panel title="Connection troubleshooting" icon="info">
            <div className="panel-body connection-troubleshooting">
              <p>
                <strong>Timeout:</strong> check the address, VPN, runner, and
                host firewall. The runner’s self-check cannot prove access from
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
                Only inference routes are shared over HTTPS. Files, downloads,
                settings and runner administration stay private.
              </p>
            </div>
          </Panel>
        </div>
      </div>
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
        Checked on the runner computer. Client certificate trust and internet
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
    <details className="connection-details">
      <summary>Client certificate setup</summary>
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
          CA exported by your runner before trusting it.
        </p>
      )}
      {os === "windows" && (
        <p className="form-help">
          Open <code>certmgr.msc</code>. Under Current User → Trusted Root
          Certification Authorities → Certificates, choose All Tasks → Import
          and import <code>llama-deck-ca.crt</code>. Confirm the certificate
          belongs to your runner.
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
    </details>
  );
}
function CopyField({
  label,
  value,
  onCopy,
  prominent = false,
}: {
  label: string;
  value: string;
  onCopy: (value: string) => void;
  prominent?: boolean;
}) {
  return (
    <div className={`connection-copy-field ${prominent ? "prominent" : ""}`}>
      <span>{label}</span>
      <div>
        <code>{value}</code>
        <button
          className="icon-button"
          aria-label={`Copy ${label}`}
          onClick={() => onCopy(value)}
        >
          <Icon name="copy" />
        </button>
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
    <details className="connection-details">
      <summary>{title}</summary>
      <Code text={text} onCopy={onCopy} />
    </details>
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
