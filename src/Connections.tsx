import { useState } from "react";
import type { Settings, RemoteAccessStatus } from "./lib/types";
import {
  connectionConfig,
  profileContext,
  type ConnectionMode,
} from "./lib/connections";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  LockedSection,
  Notice,
  PageHeading,
  Panel,
  Select,
} from "./ui";
type Harness = "opencode" | "pi" | "deepseek" | "curl";
export function Connections({
  settings,
  remoteStatus,
  onCopy,
  onOpenSettings,
  onOpenLibrary,
}: {
  settings: Settings;
  remoteStatus: RemoteAccessStatus | null;
  onCopy: (text: string) => void;
  onOpenSettings: () => void;
  onOpenLibrary: () => void;
}) {
  const [harness, setHarness] = useState<Harness>("opencode");
  const [mode, setMode] = useState<ConnectionMode>("local");
  const [exampleAlias, setExampleAlias] = useState("");
  const remoteUrl =
    remoteStatus?.url ||
    (settings.remoteAccess.advertisedHost
      ? `https://${settings.remoteAccess.advertisedHost.includes(":") && !settings.remoteAccess.advertisedHost.startsWith("[") ? `[${settings.remoteAccess.advertisedHost}]` : settings.remoteAccess.advertisedHost}:${settings.remoteAccess.port}`
      : null);
  const config = connectionConfig(
    settings.apiPort,
    settings.modelProfiles,
    settings.contextSize,
    mode,
    remoteUrl,
  );
  const profiles = config.profiles;
  const alias = profiles.some((p) => p.apiAlias === exampleAlias)
    ? exampleAlias
    : profiles[0]?.apiAlias || "";
  const directLocked =
    mode === "direct" && (!settings.remoteAccess.enabled || !remoteUrl);
  const snippets = {
    opencode: config.opencode,
    pi: config.pi,
    curl: alias ? config.curlFor(alias) : "",
  };
  return (
    <>
      <PageHeading
        title="Connections"
        description="API endpoints and provider configuration for coding clients."
      />
      <div className="connections-layout">
        <div>
          <Panel title="API endpoint" icon="plug">
            <div className="panel-body">
              <div className="tabs" style={{ marginBottom: 18 }}>
                {[
                  ["local", "This computer"],
                  ["ssh", "SSH tunnel"],
                  ["direct", "Remote HTTPS"],
                ].map(([id, label]) => (
                  <button
                    key={id}
                    className={`tab ${mode === id ? "active" : ""}`}
                    onClick={() => setMode(id as ConnectionMode)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <LockedSection
                locked={directLocked}
                title="Remote HTTPS is not configured"
                reason="Enable remote access and configure a reachable hostname or IP address in Settings."
                action={<Button onClick={onOpenSettings}>Open Settings</Button>}
              >
                <div className="endpoint-row">
                  {config.api}
                  <button
                    className="icon-button"
                    aria-label="Copy API URL"
                    onClick={() => onCopy(config.api)}
                  >
                    <Icon name="copy" />
                  </button>
                </div>
                {mode === "local" && (
                  <p className="form-help" style={{ marginTop: 13 }}>
                    Loopback endpoint for clients on this computer. A client
                    request loads the requested API profile automatically.
                  </p>
                )}
                {mode === "ssh" && (
                  <>
                    <p className="section-caption" style={{ marginTop: 16 }}>
                      Run on the client computer. Replace the SSH user and
                      server hostname.
                    </p>
                    <Code
                      text={`ssh -N -L 18082:127.0.0.1:${settings.apiPort} user@linux-server.local`}
                      onCopy={onCopy}
                    />
                    <p className="form-help" style={{ marginTop: 12 }}>
                      Keep the tunnel running. Project files and tool execution
                      remain on the computer running the coding client.
                    </p>
                  </>
                )}
                {mode === "direct" && (
                  <>
                    {!remoteStatus?.running && (
                      <Notice>
                        Start the runner in Overview to activate this HTTPS
                        endpoint. Managed certificates are generated on first
                        start.
                      </Notice>
                    )}
                    <p className="form-help" style={{ marginTop: 13 }}>
                      HTTPS with a Bearer API key. Only inference endpoints are
                      available remotely; app administration stays on loopback.
                    </p>
                    <Notice>
                      Set <code>LLAMA_DECK_API_KEY</code> in the client’s
                      environment using the key revealed in Settings. Exported
                      provider configurations contain an environment reference.
                    </Notice>
                    <p className="section-caption">
                      For the app’s managed certificates, copy the CA
                      certificate from Settings and save it on the client as{" "}
                      <code>~/.config/llama-deck/ca.pem</code>.
                    </p>
                    <Code
                      text={
                        'export NODE_EXTRA_CA_CERTS="$HOME/.config/llama-deck/ca.pem"'
                      }
                      onCopy={onCopy}
                    />
                    <p className="form-help" style={{ marginTop: 12 }}>
                      Start Node-based clients from this environment. For cURL,
                      add <code>--cacert ~/.config/llama-deck/ca.pem</code>. A
                      publicly trusted custom certificate normally needs no
                      additional CA.
                    </p>
                  </>
                )}
              </LockedSection>
            </div>
          </Panel>
          <div style={{ height: 21 }} />
          <LockedSection
            locked={directLocked}
            title="Configure remote access first"
            reason="Provider exports need the HTTPS endpoint configured in Settings."
            action={<Button onClick={onOpenSettings}>Open Settings</Button>}
          >
            <Panel title="Provider configuration" icon="terminal">
              <div className="panel-body">
                <div className="tabs">
                  {[
                    ["opencode", "OpenCode"],
                    ["pi", "Pi agent"],
                    ["deepseek", "DeepSeek Harness"],
                    ["curl", "cURL"],
                  ].map(([id, label]) => (
                    <button
                      key={id}
                      className={`tab ${harness === id ? "active" : ""}`}
                      onClick={() => setHarness(id as Harness)}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                {!profiles.length && (
                  <Empty
                    icon="layers"
                    title="No API profiles are exposed"
                    action={
                      <Button onClick={onOpenLibrary}>
                        Open model library
                      </Button>
                    }
                  >
                    Enable at least one API profile in the model library.
                  </Empty>
                )}
                {profiles.length > 0 &&
                  (harness === "deepseek" ? (
                    <div className="step-list">
                      <Step n={1} title="Add a custom model API">
                        In Settings → Models, add provider{" "}
                        <code>llama-deck</code> and select OpenAI Chat
                        Completions.
                      </Step>
                      <Step n={2} title="Configure the endpoint">
                        Base URL: <code>{config.api}</code>.{" "}
                        {mode === "direct"
                          ? "Use the API key from Llama Deck Settings."
                          : "Use local as the dummy key if the client requires one."}
                      </Step>
                      <Step n={3} title="Fetch the API catalog">
                        Fetch all available models. Each alias in the table has
                        its own context allocation. Select the profile in the
                        client; the runner loads it on demand.
                      </Step>
                    </div>
                  ) : (
                    <>
                      {harness === "curl" ? (
                        <div className="form-field">
                          <label htmlFor="example-profile">
                            Example API profile
                          </label>
                          <Select
                            id="example-profile"
                            value={alias}
                            onChange={(e) => setExampleAlias(e.target.value)}
                          >
                            {profiles.map((p) => (
                              <option key={p.id} value={p.apiAlias}>
                                {p.apiAlias}
                              </option>
                            ))}
                          </Select>
                        </div>
                      ) : (
                        <p className="section-caption">
                          Merge this provider into{" "}
                          <span className="path-inline">
                            {harness === "opencode"
                              ? "~/.config/opencode/opencode.json"
                              : "~/.pi/agent/models.json"}
                          </span>
                          . It includes every enabled profile and does not force
                          a default model.
                        </p>
                      )}
                      <Code text={snippets[harness]} onCopy={onCopy} />
                      {harness === "opencode" && (
                        <p className="form-help" style={{ marginTop: 13 }}>
                          Select an alias in OpenCode’s model menu. Avoid a
                          different background-task model on a one-model GPU
                          server, since clients can otherwise trigger repeated
                          model switches.
                        </p>
                      )}
                      {harness === "pi" && (
                        <p className="form-help" style={{ marginTop: 13 }}>
                          Open <code>/model</code> to reload the provider
                          configuration and choose an alias.
                        </p>
                      )}
                    </>
                  ))}
              </div>
            </Panel>
          </LockedSection>
        </div>
        <div className="stack">
          <Panel
            title="Exposed API profiles"
            icon="layers"
            action={<Badge tone="neutral">{profiles.length}</Badge>}
          >
            {profiles.length ? (
              <div className="profile-catalog">
                {profiles.map((p) => (
                  <div className="profile-catalog-row" key={p.id}>
                    <strong>{p.apiAlias}</strong>
                    <span>{p.name}</span>
                    <div>
                      <Badge tone="neutral">
                        {profileContext(
                          p,
                          settings.contextSize,
                        ).toLocaleString()}{" "}
                        context
                      </Badge>
                      <Badge tone="neutral">
                        {p.draft
                          ? `${p.draft.specType === "draft-dflash" ? "DFlash" : "Draft"} · ${p.draft.draftMax} tokens`
                          : "No draft"}
                      </Badge>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <Empty icon="layers" title="No exposed profiles" />
            )}
          </Panel>
          <Panel title="Network requirements" icon="globe">
            <div className="panel-body">
              <p className="status-description">
                On the LAN, use the server’s reachable IP or hostname. Outside
                the LAN, direct HTTPS requires a public address and TCP port
                forwarding, or a VPN that connects the two computers.
              </p>
              <p className="status-description" style={{ marginTop: 13 }}>
                The app does not create a hosted relay or open router ports. The
                advertised hostname must match the TLS certificate.
              </p>
            </div>
          </Panel>
          <Panel title="Client behavior" icon="info">
            <div className="panel-body">
              <p className="status-description">
                All exposed aliases are available in the API catalog. Model
                loading follows client requests. Draft models stay attached to
                their target profile.
              </p>
              <p className="status-description" style={{ marginTop: 13 }}>
                Tool calling and reasoning depend on the model template and the
                client. Conversation history, files and permissions belong to
                the coding client.
              </p>
            </div>
          </Panel>
        </div>
      </div>
    </>
  );
}
function Code({
  text,
  onCopy,
}: {
  text: string;
  onCopy: (text: string) => void;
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
  children: React.ReactNode;
}) {
  return (
    <div className="step-row">
      <span className="step-number">{n}</span>
      <div className="step-copy">
        <h3>{title}</h3>
        <p>{children}</p>
      </div>
    </div>
  );
}
