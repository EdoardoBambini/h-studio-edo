import { useState } from "react";
import { connectionConfig } from "./lib/connections";
import { Icon } from "./icons";
import { Badge, Button, Notice, PageHeading, Panel } from "./ui";
type Harness = "opencode" | "pi" | "deepseek" | "curl";
export function Connections({
  port,
  modelId,
  contextSize,
  onCopy,
}: {
  port: number;
  modelId?: string;
  contextSize: number;
  onCopy: (text: string) => void;
}) {
  const [harness, setHarness] = useState<Harness>("opencode");
  const [remote, setRemote] = useState(false);
  const {api, model, output, opencode, pi, curl} = connectionConfig(port,modelId,contextSize,remote);
  const snippets = { opencode, pi, curl };
  return (
    <>
      <PageHeading
        title="Connections"
        description="Your local models, in the tools you already use."
      />
      <div className="connections-layout">
        <div>
          <Panel
            title="OpenAI-compatible API"
            icon="plug"
            action={<Badge>Local endpoint</Badge>}
          >
            <div className="panel-body">
              <p className="status-description">
                Llama Deck runs the model. Your coding agent connects to its API
                and keeps control of its own workspace and tools.
              </p>
              <div className="endpoint-row">
                {api}
                <button
                  className="icon-button"
                  aria-label="Copy API URL"
                  onClick={() => onCopy(api)}
                >
                  <Icon name="copy" />
                </button>
              </div>
              <div className="tabs" style={{ marginTop: 20, marginBottom: 0 }}>
                <button
                  className={`tab ${!remote ? "active" : ""}`}
                  onClick={() => setRemote(false)}
                >
                  On this computer
                </button>
                <button
                  className={`tab ${remote ? "active" : ""}`}
                  onClick={() => setRemote(true)}
                >
                  From another computer
                </button>
              </div>
              {remote && (
                <div style={{ marginTop: 18 }}>
                  <p className="section-caption">
                    Run this on your Mac or Windows client. Replace the user and
                    hostname with your Linux server.
                  </p>
                  <div className="code-wrap">
                    <button
                      className="code-copy"
                      aria-label="Copy SSH tunnel"
                      onClick={() =>
                        onCopy(
                          `ssh -N -L 18082:127.0.0.1:${port} user@linux-server.local`,
                        )
                      }
                    >
                      <Icon name="copy" />
                    </button>
                    <pre className="code-block">{`ssh -N -L 18082:127.0.0.1:${port} user@linux-server.local`}</pre>
                  </div>
                  <p className="form-help" style={{ marginTop: 10 }}>
                    Keep the terminal open while using the connection. The model
                    runs on Linux; project files and tool execution stay on the
                    agent’s computer.
                  </p>
                </div>
              )}
            </div>
          </Panel>
          <div style={{ height: 21 }} />
          <Panel title="Connect a harness" icon="terminal">
            <div className="panel-body">
              <div className="tabs">
                <button
                  className={`tab ${harness === "opencode" ? "active" : ""}`}
                  onClick={() => setHarness("opencode")}
                >
                  OpenCode
                </button>
                <button
                  className={`tab ${harness === "pi" ? "active" : ""}`}
                  onClick={() => setHarness("pi")}
                >
                  Pi agent
                </button>
                <button
                  className={`tab ${harness === "deepseek" ? "active" : ""}`}
                  onClick={() => setHarness("deepseek")}
                >
                  DeepSeek Harness
                </button>
                <button
                  className={`tab ${harness === "curl" ? "active" : ""}`}
                  onClick={() => setHarness("curl")}
                >
                  cURL
                </button>
              </div>
              {!modelId && (
                <Notice>
                  Expose a model in the Library to get an exact model ID.
                  Replace <code>your-model-id</code> in these examples.
                </Notice>
              )}
              {harness === "deepseek" ? (
                <>
                  <p className="section-caption">
                    In DeepSeek Harness, open Settings → Models → Add model
                    provider.
                  </p>
                  <div className="step-list">
                    <Step n={1} title="Choose a custom model API">
                      Provider ID: <code>llama-deck</code> · Display name: Llama
                      Deck.
                    </Step>
                    <Step n={2} title="Use OpenAI Chat Completions">
                      Set the base URL to <code>{api}</code>. If a key is
                      required, use <code>local</code> for this unauthenticated
                      loopback endpoint.
                    </Step>
                    <Step n={3} title="Fetch and select the model">
                      Select <code>{model}</code>. Set context to{" "}
                      {contextSize.toLocaleString()} tokens and maximum output
                      to {output.toLocaleString()} tokens.
                    </Step>
                  </div>
                </>
              ) : (
                <>
                  <p className="section-caption">
                    {harness === "opencode" ? (
                      <>
                        Merge this provider into{" "}
                        <span className="path-inline">
                          ~/.config/opencode/opencode.json
                        </span>
                        .
                      </>
                    ) : harness === "pi" ? (
                      <>
                        Merge this provider into{" "}
                        <span className="path-inline">
                          ~/.pi/agent/models.json
                        </span>
                        .
                      </>
                    ) : (
                      "Test the streamed chat endpoint from a terminal."
                    )}
                  </p>
                  <div className="code-wrap">
                    <button
                      className="code-copy"
                      aria-label="Copy provider configuration"
                      onClick={() => onCopy(snippets[harness])}
                    >
                      <Icon name="copy" />
                    </button>
                    <pre className="code-block">{snippets[harness]}</pre>
                  </div>
                </>
              )}
              {harness === "pi" && (
                <p className="form-help" style={{ marginTop: 14 }}>
                  The example uses a non-thinking model. Match the reasoning
                  field to your model before saving.
                </p>
              )}
              {harness === "opencode" && (
                <p className="form-help" style={{ marginTop: 14 }}>
                  Preserve your existing providers and permissions. Use the same
                  model for background tasks to avoid repeated GPU reloads.
                </p>
              )}
            </div>
          </Panel>
        </div>
        <div className="stack">
          <Panel title="Connection checklist" icon="check">
            <div className="panel-body">
              <div className="step-list" style={{ marginTop: 0 }}>
                <Step n={1} title="Start Llama Deck’s runner">
                  Use the Overview page. The app serves the models you expose in
                  your Library.
                </Step>
                <Step n={2} title="Use the exact model ID">
                  A friendly display name can differ from the API model ID.
                  Check <code>/v1/models</code>.
                </Step>
                <Step n={3} title="Match the context allocation">
                  Use the runner’s configured context, rather than the model’s
                  theoretical maximum.
                </Step>
              </div>
            </div>
          </Panel>
          <div className="quick-card">
            <Icon name="shield" />
            <div>
              <h3>A direct connection</h3>
              <p>
                No account, cloud relay or subscription. Local inference works
                offline; model discovery and downloads use Hugging Face.
              </p>
            </div>
          </div>
          <div className="quick-card">
            <Icon name="info" />
            <div>
              <h3>Chat and agent support differ</h3>
              <p>
                Tool calls depend on the model’s chat template and the harness.
                A successful chat response alone does not establish coding-agent
                compatibility.
              </p>
            </div>
          </div>
        </div>
      </div>
    </>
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
