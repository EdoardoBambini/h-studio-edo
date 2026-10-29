import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "./lib/bridge";
import type { Settings, ScannedModel } from "./lib/types";
import type {
  AgentApproval,
  AgentConfig,
  AgentEstimate,
  AgentEvent,
  AgentMessage,
  AgentSession,
  AgentSkill,
} from "./lib/agent";
import {
  agentIsWorking,
  approvalPreview,
  humanTool,
  safeExternalUrl,
  sessionLabel,
} from "./lib/agent";
import { contextLabel, resolveModelContext } from "./lib/modelContext";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  Field,
  Modal,
  Notice,
  Select,
  Switch,
  Tooltip,
  number,
} from "./ui";
import "./harness.css";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);
// Keep unsent session drafts when moving to another page in the desktop app.
const SESSION_DRAFTS = new Map<string, string>();
const FEATURES = [
  {
    key: "projectFiles",
    label: "Read project",
    detail: "List, search and read files inside the selected folder.",
    icon: "folder",
  },
  {
    key: "editFiles",
    label: "Edit files",
    detail: "Preview and approve every write or edit before it runs.",
    icon: "file",
  },
  {
    key: "shell",
    label: "Terminal",
    detail:
      "Approve each command. Commands run with your account’s permissions, outside a sandbox.",
    icon: "terminal",
  },
  {
    key: "internet",
    label: "Internet",
    detail:
      "Search the web and read public HTTPS pages. Approve each query or page request.",
    icon: "globe",
  },
  {
    key: "skills",
    label: "Skills",
    detail: "Send a small index; load full instructions only when needed.",
    icon: "layers",
  },
] as const;

export function Harness({
  native,
  settings,
  library,
  running,
  runnerBusy,
  onStartRunner,
  onOpenLibrary,
  onNotify,
  sidebarOpen = true,
}: {
  sidebarOpen?: boolean;
  native: boolean;
  settings: Settings;
  library: ScannedModel[];
  running: boolean;
  runnerBusy: boolean;
  onStartRunner: () => void;
  onOpenLibrary: () => void;
  onNotify: (text: string, error?: boolean) => void;
}) {
  const profiles = settings.modelProfiles.filter((profile) => profile.enabled);
  const profileLabel = (item: Settings["modelProfiles"][number]) => {
    const label = item.name || item.apiAlias;
    const duplicate = profiles.some(
      (other) =>
        other.id !== item.id && (other.name || other.apiAlias) === label
    );
    return duplicate ? `${label} · ${item.apiAlias}` : label;
  };
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  const [session, setSession] = useState<AgentSession | null>(null);
  const [estimate, setEstimate] = useState<AgentEstimate | null>(null);
  const [skills, setSkills] = useState<AgentSkill[]>([]);
  const [approval, setApproval] = useState<AgentApproval | null>(null);
  const [busy, setBusy] = useState(false);
  const gate = useRef(false);
  const [loaded, setLoaded] = useState(!native);
  const [error, setError] = useState<string | null>(null);
  const [text, setText] = useState("");
  const drafts = useRef(SESSION_DRAFTS);
  const draftSession = useRef<string | null>(null);
  const textRef = useRef(text);
  textRef.current = text;
  const [workingLabel, setWorkingLabel] = useState("Working");
  const [toolsOpen, setToolsOpen] = useState(false);
  const [projectOpen, setProjectOpen] = useState(false);
  const [project, setProject] = useState("");
  const [fullAccessConfirm, setFullAccessConfirm] = useState(false);
  const [deleteConfirm, setDeleteConfirm] = useState(false);
  const [searchUrl, setSearchUrl] = useState("");
  const transcript = useRef<HTMLDivElement>(null);
  const autoScroll = useRef(true);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const refreshEpoch = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const messageInput = useRef<HTMLTextAreaElement>(null);
  const attachmentCount = useRef(0);
  const isWorking = agentIsWorking(session?.status);
  const profile = profiles.find(
    (item) => item.apiAlias === session?.profileAlias
  );
  const model = library.find((item) => item.path === profile?.modelPath);
  const context = profile
    ? resolveModelContext(profile, settings.contextSize, model)
    : null;
  const effortLevels = model?.capabilities?.reasoningEffortLevels || [];

  const refreshList = useCallback(async () => {
    if (!native) return;
    const list = await api.agentSessions();
    setSessions(list);
    setLoaded(true);
    setSelected((current) =>
      current && list.some((item) => item.id === current)
        ? current
        : list[0]?.id || null
    );
  }, [native]);
  const refreshSession = useCallback(
    async (id: string, includeEstimates = true) => {
      const epoch = ++refreshEpoch.current;
      const values = await Promise.all([
        api.agentSession(id),
        api.agentPendingApproval(id),
      ]);
      if (selectedRef.current !== id || epoch !== refreshEpoch.current) return;
      setSession(values[0]);
      setApproval(values[1]);
      setSessions((current) =>
        current.map((item) => (item.id === id ? values[0] : item))
      );
      if (includeEstimates) {
        const [cost, catalog] = await Promise.all([
          api.agentEstimate(id),
          api.agentSkills(id),
        ]);
        if (selectedRef.current === id && epoch === refreshEpoch.current) {
          setEstimate(cost);
          setSkills(catalog);
        }
      }
    },
    []
  );
  const report = useCallback((error: unknown) => {
    setError(errorText(error));
  }, []);
  useEffect(
    () => () => {
      if (draftSession.current)
        drafts.current.set(draftSession.current, textRef.current);
    },
    []
  );
  useEffect(() => {
    if (native) void refreshList().catch(report);
  }, [native, refreshList, report]);
  useEffect(() => {
    if (draftSession.current)
      drafts.current.set(draftSession.current, textRef.current);
    draftSession.current = selected;
    setText(selected ? drafts.current.get(selected) || "" : "");
    ++refreshEpoch.current;
    setSession(null);
    setApproval(null);
    setEstimate(null);
    setSkills([]);
    setError(null);
    autoScroll.current = true;
    if (selected && native) void refreshSession(selected).catch(report);
  }, [selected, native, refreshSession, report]);
  useEffect(() => {
    setSearchUrl(session?.config.searxngUrl || "");
  }, [session?.id, session?.config.searxngUrl]);
  useEffect(() => {
    if (!native || !selected) return;
    let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight || !agentIsWorking(sessionRef.current?.status)) return;
      inFlight = true;
      void refreshSession(selected, false)
        .catch(report)
        .finally(() => {
          inFlight = false;
        });
    }, 1500);
    return () => clearInterval(timer);
  }, [native, selected, refreshSession, report]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let streamTimer: ReturnType<typeof setTimeout> | undefined;
    const queueRefresh = (id: string, full = false) => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        void refreshSession(id, full).catch(report);
        if (full) void refreshList().catch(report);
      }, 70);
    };
    void listen<AgentEvent>("agent-event", ({ payload: event }) => {
      if (selectedRef.current !== event.sessionId) {
        if (event.kind === "status" || event.kind === "error")
          void refreshList().catch(report);
        return;
      }
      if (event.kind === "delta" || event.kind === "reasoning") {
        if (!streamTimer)
          streamTimer = setTimeout(() => {
            streamTimer = undefined;
            void refreshSession(event.sessionId, false).catch(report);
          }, 120);
        setWorkingLabel(event.kind === "reasoning" ? "Thinking" : "Responding");
      } else if (event.kind === "approval") {
        setApproval(event.approval || null);
        setWorkingLabel("Waiting for approval");
        queueRefresh(event.sessionId);
      } else {
        if (
          [
            "tool_start",
            "tool_result",
            "usage",
            "compaction",
            "status",
          ].includes(event.kind)
        ) {
          clearTimeout(streamTimer);
          streamTimer = undefined;
          if (event.kind === "tool_start")
            setWorkingLabel(
              event.text ? humanTool(event.text) : "Using a tool"
            );
          const finished =
            event.kind === "status" &&
            ["finished", "cancelled"].includes(event.text || "");
          queueRefresh(
            event.sessionId,
            finished || event.kind === "compaction"
          );
        }
        if (event.kind === "error" && event.text !== "Cancelled") {
          setError(event.text || "Agent request failed.");
          queueRefresh(event.sessionId, true);
        }
      }
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(report);
    return () => {
      disposed = true;
      unlisten?.();
      clearTimeout(timer);
      clearTimeout(streamTimer);
    };
  }, [native, refreshList, refreshSession, report]);
  useEffect(() => {
    const scroller = transcript.current;
    if (!scroller) return;
    // Keep the newest message in view as the window/sidebar changes width.
    // A reader who has scrolled up retains control of the transcript.
    const observer = new ResizeObserver(() => {
      if (autoScroll.current) scroller.scrollTop = scroller.scrollHeight;
    });
    observer.observe(scroller);
    if (scroller.firstElementChild)
      observer.observe(scroller.firstElementChild);
    return () => observer.disconnect();
  }, [session?.id]);
  useEffect(() => {
    if (session?.id) messageInput.current?.focus();
  }, [session?.id]);
  useEffect(() => {
    const input = messageInput.current;
    if (!input) return;
    input.style.height = "auto";
    input.style.height = `${Math.min(180, input.scrollHeight)}px`;
  }, [text, session?.id]);
  useEffect(() => {
    if (autoScroll.current)
      transcript.current?.scrollTo({
        top: transcript.current.scrollHeight,
        behavior: "auto",
      });
  }, [session?.messages, approval]);

  const operation = async (work: () => Promise<void>) => {
    if (gate.current) return;
    gate.current = true;
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (error) {
      report(error);
    } finally {
      gate.current = false;
      setBusy(false);
    }
  };
  const create = () =>
    void operation(async () => {
      const created = await api.agentCreate(
        "",
        session?.profileAlias && profile
          ? session.profileAlias
          : profiles[0]?.apiAlias || ""
      );
      setSessions((current) => [created, ...current]);
      setSelected(created.id);
      setToolsOpen(false);
    });
  const configure = (
    patch: Partial<AgentConfig>,
    alias = session?.profileAlias,
    projectDirectory?: string
  ) => {
    if (!session || !alias || isWorking) return;
    const id = session.id;
    void operation(async () => {
      const saved = await api.agentConfigure(
        id,
        alias,
        {
          ...session.config,
          ...patch,
        },
        projectDirectory
      );
      if (selectedRef.current === id) setSession(saved);
      await refreshSession(id);
    });
  };
  const applyProject = () => {
    if (!session || isWorking) return;
    const id = session.id;
    void operation(async () => {
      const saved = await api.agentConfigure(
        id,
        session.profileAlias,
        session.config,
        project
      );
      if (selectedRef.current === id) setSession(saved);
      setProjectOpen(false);
      await refreshSession(id);
    });
  };
  const send = () => {
    if (!session || !text.trim() || isWorking || busy || !running || !profile)
      return;
    const submitted = text;
    const id = session.id;
    autoScroll.current = true;
    void operation(async () => {
      await api.agentSend(id, submitted);
      drafts.current.set(id, "");
      textRef.current = "";
      if (selectedRef.current === id) {
        setText("");
        setApproval(null);
        setWorkingLabel("Working");
      }
      await refreshSession(id, false);
    });
  };
  const importText = async (file: File) => {
    if (file.size > 96 * 1024) {
      onNotify(
        "Attach a text file smaller than 96 KiB, or let the agent read it from the project.",
        true
      );
      return;
    }
    const content = await file.text();
    if (content.includes("\u0000")) {
      onNotify("This attachment appears to be binary. Use a text file.", true);
      return;
    }
    attachmentCount.current += 1;
    setText(
      (previous) =>
        `${previous}${previous ? "\n\n" : ""}[Attached text: ${
          file.name
        }]\n${content}\n[End attachment]`
    );
  };

  return (
    <div className="agent-page">
      {error && (
        <Notice tone="warning">
          {error}
          <button
            className="agent-dismiss"
            aria-label="Dismiss error"
            onClick={() => setError(null)}
          >
            <Icon name="close" />
          </button>
        </Notice>
      )}
      {!profiles.length && (
        <Empty
          icon="layers"
          title="Expose a model profile first"
          action={
            <Button icon="folder" onClick={onOpenLibrary}>
              Open model library
            </Button>
          }
        >
          Create or enable an API profile, then choose it for a session.
        </Empty>
      )}
      {profiles.length > 0 && (
        <div className={`agent-workspace ${sidebarOpen ? "with-sidebar" : ""}`}>
          {sidebarOpen && (
            <aside
              className="agent-sessions"
              id="agent-session-sidebar"
              aria-label="Chats"
            >
              <Button
                icon="plus"
                disabled={!native || !profiles.length || busy}
                disabledReason={
                  !native
                    ? "Open the desktop app to chat."
                    : "Expose an API profile first."
                }
                onClick={create}
              >
                New chat
              </Button>
              <div className="agent-sessions-heading">Recent chats</div>
              {!loaded ? (
                <p className="agent-small">Loading sessions…</p>
              ) : sessions.length ? (
                sessions.map((item) => (
                  <button
                    key={item.id}
                    className={`agent-session-item ${
                      selected === item.id ? "selected" : ""
                    }`}
                    onClick={() => setSelected(item.id)}
                  >
                    <span>
                      <i
                        className={`dot ${
                          agentIsWorking(item.status) ? "" : "gray"
                        }`}
                      />
                      {item.title}
                    </span>
                    <small>{sessionLabel(item)}</small>
                  </button>
                ))
              ) : (
                <p className="agent-small">
                  Your conversations will appear here.
                </p>
              )}
            </aside>
          )}
          <section className="agent-main" aria-label="Agent conversation">
            {!session ? (
              <Empty
                icon="message"
                title={
                  selected ? "Opening chat…" : "What would you like to work on?"
                }
                action={
                  !selected ? (
                    <Button
                      icon="plus"
                      disabled={!native || !profiles.length}
                      onClick={create}
                    >
                      New chat
                    </Button>
                  ) : undefined
                }
              >
                Choose a model, attach a project and adjust tools from the
                composer.
              </Empty>
            ) : (
              <>
                <div className="agent-content">
                  <div className="agent-chat-column">
                    <div
                      className="agent-transcript"
                      ref={transcript}
                      onScroll={(event) => {
                        const node = event.currentTarget;
                        autoScroll.current =
                          node.scrollHeight -
                            node.scrollTop -
                            node.clientHeight <
                          100;
                      }}
                      aria-label="Conversation history"
                      role="log"
                      aria-live="off"
                    >
                      <div className="agent-transcript-content">
                        {!session.messages.length && (
                          <div className="agent-welcome">
                            <h2>What would you like to work on?</h2>
                            <p>
                              {session.projectDirectory
                                ? "The selected project stays on this computer. Enable tools to let the agent work with it."
                                : "Choose a model below. Add a project when you need to work with files."}
                            </p>
                            <div className="agent-suggestions">
                              {[
                                "Explain how this project works",
                                "Review the latest changes",
                                "Help me investigate a bug",
                              ].map((prompt) => (
                                <button
                                  key={prompt}
                                  onClick={() => setText(prompt)}
                                >
                                  {prompt}
                                  <Icon name="arrowRight" />
                                </button>
                              ))}
                            </div>
                          </div>
                        )}
                        {session.contextSummary && (
                          <details className="agent-compaction">
                            <summary>
                              <Icon name="layers" />
                              Earlier context compacted
                            </summary>
                            <pre>{session.contextSummary}</pre>
                          </details>
                        )}
                        {session.messages.map((item, index) => (
                          <Message
                            key={item.id}
                            message={item}
                            streaming={
                              isWorking &&
                              index === session.messages.length - 1 &&
                              item.role === "assistant"
                            }
                            onCopy={(value) => {
                              void navigator.clipboard
                                .writeText(value)
                                .catch((error) =>
                                  onNotify(errorText(error), true)
                                );
                            }}
                          />
                        ))}
                        {isWorking && !approval && (
                          <div className="agent-working">
                            <i className="agent-pulse" />
                            {workingLabel}…
                          </div>
                        )}
                        {approval && (
                          <section
                            className="agent-approval"
                            aria-label="Tool approval required"
                          >
                            <div className="agent-approval-heading">
                              <Icon name="shield" />
                              <strong>{humanTool(approval.toolName)}</strong>
                              <Badge tone="warning">Approval required</Badge>
                            </div>
                            <p>{approval.explanation}</p>
                            <ApprovalContent approval={approval} />
                            <div className="agent-approval-actions">
                              <Button
                                disabled={busy}
                                onClick={() =>
                                  void operation(async () => {
                                    await api.agentApprove(
                                      session.id,
                                      approval.id,
                                      false
                                    );
                                    setApproval(null);
                                    await refreshSession(session.id, false);
                                  })
                                }
                              >
                                Deny
                              </Button>
                              <Button
                                variant="primary"
                                disabled={busy}
                                onClick={() =>
                                  void operation(async () => {
                                    await api.agentApprove(
                                      session.id,
                                      approval.id,
                                      true
                                    );
                                    setApproval(null);
                                    await refreshSession(session.id, false);
                                  })
                                }
                              >
                                Allow once
                              </Button>
                            </div>
                          </section>
                        )}
                        {session.lastError &&
                          session.lastError !== "Cancelled" && (
                            <Notice tone="warning">{session.lastError}</Notice>
                          )}
                      </div>
                    </div>
                    <div className="agent-composer-wrap">
                      <div className="agent-composer">
                        {!running && (
                          <div className="agent-runner-prompt">
                            <span>
                              <i className="dot gray" />
                              Runner stopped
                            </span>
                            <Button
                              small
                              variant="primary"
                              icon="play"
                              busy={runnerBusy}
                              disabled={!native}
                              onClick={onStartRunner}
                            >
                              Start runner
                            </Button>
                          </div>
                        )}
                        {!profile && (
                          <Notice tone="warning">
                            This profile is no longer exposed. Choose an
                            available profile below.
                          </Notice>
                        )}
                        <div className="agent-composer-model-row">
                          <Tooltip
                            content={
                              isWorking
                                ? "Stop this turn before changing model."
                                : "Change model without starting a new chat."
                            }
                          >
                            <span className="agent-model-select">
                              <Select
                                aria-label="Chat model"
                                value={session.profileAlias}
                                disabled={busy || isWorking}
                                onChange={(event) =>
                                  configure(
                                    { reasoningEffort: null },
                                    event.target.value
                                  )
                                }
                              >
                                {!profile && (
                                  <option value={session.profileAlias}>
                                    {session.profileAlias} · unavailable
                                  </option>
                                )}
                                {profiles.map((item) => (
                                  <option value={item.apiAlias} key={item.id}>
                                    {profileLabel(item)}
                                  </option>
                                ))}
                              </Select>
                            </span>
                          </Tooltip>
                          <Tooltip
                            content={
                              isWorking
                                ? "Stop this turn before changing permissions."
                                : session.config.permissionMode === "fullAccess"
                                ? "Enabled tools run without asking for approval."
                                : "Review edits, commands and internet requests before they run."
                            }
                          >
                            <span className="agent-permission-select">
                              <Select
                                aria-label="Tool permissions"
                                value={session.config.permissionMode || "ask"}
                                disabled={busy || isWorking}
                                onChange={(event) =>
                                  event.target.value === "fullAccess"
                                    ? setFullAccessConfirm(true)
                                    : configure({ permissionMode: "ask" })
                                }
                              >
                                <option value="ask">Ask for approval</option>
                                <option value="fullAccess">Full access</option>
                              </Select>
                            </span>
                          </Tooltip>
                          {effortLevels.length > 0 && (
                            <Tooltip
                              content={
                                isWorking
                                  ? "Stop this turn before changing reasoning."
                                  : "Reasoning levels declared by the selected model."
                              }
                            >
                              <span className="agent-reasoning-select">
                                <Select
                                  aria-label="Reasoning effort"
                                  value={session.config.reasoningEffort || ""}
                                  disabled={busy || isWorking}
                                  onChange={(event) =>
                                    configure({
                                      reasoningEffort:
                                        event.target.value || null,
                                    })
                                  }
                                >
                                  <option value="">Model reasoning</option>
                                  {effortLevels.map((effort) => (
                                    <option key={effort} value={effort}>
                                      {effort}
                                    </option>
                                  ))}
                                </Select>
                              </span>
                            </Tooltip>
                          )}
                        </div>
                        <textarea
                          ref={messageInput}
                          aria-label="Message the agent"
                          placeholder={
                            session.projectDirectory
                              ? "Describe a task for this project…"
                              : "Message the model…"
                          }
                          value={text}
                          disabled={!native}
                          rows={1}
                          onChange={(event) => setText(event.target.value)}
                          onKeyDown={(event) => {
                            if (
                              event.key === "Enter" &&
                              !event.shiftKey &&
                              !event.nativeEvent.isComposing
                            ) {
                              event.preventDefault();
                              send();
                            }
                          }}
                        />
                        <div className="agent-composer-controls">
                          <div className="agent-composer-actions">
                            <input
                              type="file"
                              ref={fileInput}
                              hidden
                              accept="text/*,.md,.json,.ts,.tsx,.js,.py,.rs,.toml,.yaml,.yml,.csv,.log,.sh"
                              onChange={(event) => {
                                const file = event.target.files?.[0];
                                if (file) void importText(file).catch(report);
                                event.target.value = "";
                              }}
                            />
                            <Button
                              small
                              icon="plus"
                              ariaLabel="Attach text file"
                              disabled={busy || isWorking || !native}
                              onClick={() => fileInput.current?.click()}
                            />
                            <Tooltip
                              content={
                                session.projectDirectory ||
                                "Add a project to this chat. Existing messages stay here."
                              }
                            >
                              <span>
                                <Button
                                  small
                                  icon="folder"
                                  disabled={busy || isWorking || !native}
                                  disabledReason="Stop this turn before changing project."
                                  onClick={() => {
                                    setProject(session.projectDirectory);
                                    setProjectOpen(true);
                                  }}
                                >
                                  <span className="agent-project-label">
                                    {session.projectDirectory
                                      ? sessionLabel(session)
                                      : "Add project"}
                                  </span>
                                </Button>
                              </span>
                            </Tooltip>
                            <Button
                              small
                              icon="settings"
                              title="Tools, skills and token estimates"
                              onClick={() => setToolsOpen(true)}
                            >
                              Tools
                              <span className="agent-enabled-count">
                                {FEATURES.filter(
                                  (feature) =>
                                    session.config[feature.key] &&
                                    (![
                                      "projectFiles",
                                      "editFiles",
                                      "shell",
                                    ].includes(feature.key) ||
                                      session.projectDirectory)
                                ).length || ""}
                              </span>
                            </Button>
                          </div>
                          {isWorking ? (
                            <Button
                              small
                              icon="stop"
                              ariaLabel="Stop response"
                              title="Stop response"
                              disabled={busy}
                              onClick={() =>
                                void operation(async () => {
                                  await api.agentCancel(session.id);
                                  setApproval(null);
                                  setWorkingLabel("Stopping");
                                })
                              }
                            />
                          ) : (
                            <Button
                              small
                              variant="primary"
                              icon="arrowUp"
                              ariaLabel="Send message"
                              disabled={
                                busy ||
                                !text.trim() ||
                                !native ||
                                !running ||
                                !profile
                              }
                              disabledReason={
                                !running
                                  ? "Start the runner first."
                                  : !profile
                                  ? "Choose an exposed profile."
                                  : "Enter a message."
                              }
                              busy={busy}
                              onClick={send}
                            />
                          )}
                        </div>
                        <div className="agent-usage">
                          <Tooltip
                            content={
                              estimate?.method ||
                              "Token estimates are available after the session opens."
                            }
                          >
                            <span>
                              Added instructions ≈
                              {number(estimate?.totalOverheadTokens)} tokens
                            </span>
                          </Tooltip>
                          <span>
                            {session.usage.requests
                              ? `${number(
                                  session.usage.lastPromptTokens
                                )} input · ${number(
                                  session.usage.completionTokens
                                )} output total`
                              : "No requests yet"}
                          </span>
                          <Tooltip content={contextLabel(context)}>
                            <span>
                              {context
                                ? `${number(context)} context`
                                : "Context determined by model"}
                            </span>
                          </Tooltip>
                        </div>
                      </div>
                    </div>
                  </div>
                  {toolsOpen && (
                    <Modal
                      title="Tools & instructions"
                      description="Enable only what this chat needs. Token estimates cover instructions added to each request."
                      onClose={() => setToolsOpen(false)}
                      footer={
                        <Button
                          icon="trash"
                          variant="danger"
                          disabled={busy || isWorking}
                          disabledReason="Stop the current turn before deleting this chat."
                          onClick={() => {
                            setToolsOpen(false);
                            setDeleteConfirm(true);
                          }}
                        >
                          Delete chat
                        </Button>
                      }
                    >
                      <div className="agent-tools">
                        <div className="agent-tools-cost">
                          <span>Added instructions</span>
                          <strong>
                            ≈{number(estimate?.totalOverheadTokens)} tokens
                          </strong>
                        </div>
                        <p className="agent-small">
                          Tool results and skills loaded later add their own
                          tokens.{" "}
                          {session.config.permissionMode === "fullAccess"
                            ? "Full access is enabled: active tools run without asking."
                            : "Edits, commands and internet requests ask for approval."}
                        </p>
                        {FEATURES.map((feature) => {
                          const needsProject =
                            ["projectFiles", "editFiles", "shell"].includes(
                              feature.key
                            ) && !session.projectDirectory;
                          return (
                            <div className="agent-feature" key={feature.key}>
                              <div>
                                <div className="agent-feature-name">
                                  <Icon name={feature.icon} />
                                  <strong>{feature.label}</strong>
                                  <span>
                                    ≈
                                    {number(
                                      estimate?.featureTokens?.[feature.key]
                                    )}{" "}
                                    tok
                                  </span>
                                </div>
                                <p>
                                  {feature.key === "editFiles" &&
                                  session.config.permissionMode === "fullAccess"
                                    ? "Write and edit files inside the selected project without asking."
                                    : feature.key === "shell" &&
                                      session.config.permissionMode ===
                                        "fullAccess"
                                    ? "Run commands without asking, with your account’s permissions and outside a sandbox."
                                    : feature.key === "internet" &&
                                      session.config.permissionMode ===
                                        "fullAccess"
                                    ? "Send search queries and read public HTTPS pages without asking."
                                    : feature.detail}
                                </p>
                              </div>
                              <Switch
                                label={feature.label}
                                checked={
                                  session.config[feature.key] && !needsProject
                                }
                                disabled={busy || isWorking || needsProject}
                                disabledReason={
                                  needsProject
                                    ? "Add a project from the composer first."
                                    : "Stop this turn before changing its tools."
                                }
                                onChange={() =>
                                  configure({
                                    [feature.key]: !session.config[feature.key],
                                  })
                                }
                              />
                            </div>
                          );
                        })}
                        <div className="agent-token-breakdown">
                          <div>
                            <span>Core instructions</span>
                            <strong>≈{number(estimate?.coreTokens)}</strong>
                          </div>
                          <div>
                            <span>Tool definitions</span>
                            <strong>≈{number(estimate?.toolTokens)}</strong>
                          </div>
                          <div>
                            <span>Skill index</span>
                            <strong>
                              ≈{number(estimate?.skillIndexTokens)}
                            </strong>
                          </div>
                          <div>
                            <span>Conversation before next message</span>
                            <strong>
                              ≈{number(estimate?.conversationTokens)}
                            </strong>
                          </div>
                        </div>
                        {session.config.internet && (
                          <details className="agent-tool-settings">
                            <summary>Web search provider</summary>
                            <p className="agent-small">
                              Searches use Exa without an API key, subject to
                              its public limits. Each query is sent to the
                              provider
                              {session.config.permissionMode === "fullAccess"
                                ? "when a tool runs."
                                : "only after your approval."}{" "}
                              You can use a SearXNG server with JSON search
                              enabled instead.
                            </p>
                            <Field
                              label="SearXNG HTTPS address (optional)"
                              help="Leave empty to use Exa."
                            >
                              <input
                                className="text-input"
                                type="url"
                                placeholder="https://search.example.net"
                                value={searchUrl}
                                disabled={isWorking || busy}
                                onChange={(event) =>
                                  setSearchUrl(event.target.value)
                                }
                              />
                            </Field>
                            <Button
                              small
                              disabled={
                                busy ||
                                isWorking ||
                                searchUrl === session.config.searxngUrl
                              }
                              onClick={() =>
                                configure({ searxngUrl: searchUrl })
                              }
                            >
                              Apply search provider
                            </Button>
                          </details>
                        )}
                        {session.config.skills && (
                          <div className="agent-skills">
                            <div className="agent-tools-title">
                              <h3>Available skills</h3>
                              <Button
                                small
                                icon="plus"
                                ariaLabel="Add skills folder"
                                disabled={busy || isWorking}
                                onClick={() =>
                                  void operation(async () => {
                                    const path =
                                      await api.chooseAgentDirectory();
                                    if (path) {
                                      const config = {
                                        ...session.config,
                                        skillDirectories: [
                                          ...new Set([
                                            ...session.config.skillDirectories,
                                            path,
                                          ]),
                                        ],
                                      };
                                      await api.agentConfigure(
                                        session.id,
                                        session.profileAlias,
                                        config
                                      );
                                      await refreshSession(session.id);
                                    }
                                  })
                                }
                              />
                            </div>
                            {skills.map((skill) => (
                              <div className="agent-skill" key={skill.id}>
                                <strong>
                                  {skill.name}
                                  <span>
                                    ≈{number(skill.estimatedLoadTokens)} when
                                    loaded
                                  </span>
                                </strong>
                                <p>{skill.description}</p>
                                <small>{skill.source}</small>
                              </div>
                            ))}
                            <p className="agent-small">
                              Agent Skills format: a folder containing SKILL.md.
                              Project .agents/skills folders are discovered
                              automatically. Review external skills before
                              enabling them.
                            </p>
                            {session.config.skillDirectories.map((path) => (
                              <div className="agent-skill-path" key={path}>
                                <span>{path}</span>
                                <Button
                                  small
                                  icon="close"
                                  ariaLabel={`Remove skills folder ${path}`}
                                  disabled={busy || isWorking}
                                  onClick={() =>
                                    configure({
                                      skillDirectories:
                                        session.config.skillDirectories.filter(
                                          (item) => item !== path
                                        ),
                                    })
                                  }
                                />
                              </div>
                            ))}
                          </div>
                        )}
                        <Field
                          label="Tool steps per turn"
                          help="Prevents a turn from continuing indefinitely. You can send a follow-up when the limit is reached."
                        >
                          <Select
                            aria-label="Tool step limit"
                            value={session.config.maxSteps}
                            disabled={busy || isWorking}
                            onChange={(event) =>
                              configure({
                                maxSteps: Number(event.target.value),
                              })
                            }
                          >
                            {[8, 16, 24, 32, 64].map((limit) => (
                              <option key={limit} value={limit}>
                                {limit} steps
                              </option>
                            ))}
                          </Select>
                        </Field>
                      </div>
                    </Modal>
                  )}
                </div>
              </>
            )}
          </section>
        </div>
      )}
      {projectOpen && session && (
        <Modal
          title={session.projectDirectory ? "Change project" : "Add a project"}
          description="The conversation stays in this chat. Future file tools use the selected folder; previous messages remain in the history."
          onClose={() => {
            if (!busy) setProjectOpen(false);
          }}
          footer={
            <>
              <Button disabled={busy} onClick={() => setProjectOpen(false)}>
                Cancel
              </Button>
              <Button
                variant="primary"
                busy={busy}
                disabled={project === session.projectDirectory || isWorking}
                onClick={applyProject}
              >
                {project ? "Use project" : "Remove project"}
              </Button>
            </>
          }
        >
          <Field label="Project folder">
            <div className="form-row">
              <input
                className="text-input"
                value={project}
                placeholder="No project · chat only"
                readOnly
              />
              <Button
                icon="folder"
                disabled={busy}
                onClick={() =>
                  void operation(async () => {
                    const path = await api.chooseAgentDirectory();
                    if (path) setProject(path);
                  })
                }
              >
                Browse
              </Button>
              {project && (
                <Button
                  icon="close"
                  ariaLabel="Remove project folder"
                  disabled={busy}
                  onClick={() => setProject("")}
                />
              )}
            </div>
          </Field>
          <p className="form-help">
            Adding a folder does not enable extra tools. Adjust read, edit and
            terminal access from Tools.
          </p>
        </Modal>
      )}
      {fullAccessConfirm && session && (
        <Modal
          title="Enable full access for this chat?"
          description="Enabled tools will run without approval. You can return to Ask for approval from the composer."
          onClose={() => {
            if (!busy) setFullAccessConfirm(false);
          }}
          footer={
            <>
              <Button
                disabled={busy}
                onClick={() => setFullAccessConfirm(false)}
              >
                Cancel
              </Button>
              <Button
                variant="primary"
                busy={busy}
                disabled={isWorking}
                onClick={() => {
                  setFullAccessConfirm(false);
                  configure({ permissionMode: "fullAccess" });
                }}
              >
                Enable full access
              </Button>
            </>
          }
        >
          <p>
            File tools stay within the selected project. Terminal commands run
            with your account’s permissions, outside a sandbox. Internet tools
            can send queries and access public pages.
          </p>
          <p className="form-help">
            This changes approval behavior only. Tools that are off stay off.
          </p>
        </Modal>
      )}
      {deleteConfirm && session && (
        <Modal
          title="Delete this chat?"
          description="This removes the conversation history from Llama Deck. Project files and models are kept."
          onClose={() => setDeleteConfirm(false)}
          footer={
            <>
              <Button onClick={() => setDeleteConfirm(false)}>Cancel</Button>
              <Button
                variant="danger"
                busy={busy}
                onClick={() =>
                  void operation(async () => {
                    await api.agentDelete(session.id);
                    setDeleteConfirm(false);
                    setSelected(null);
                    await refreshList();
                  })
                }
              >
                Delete chat
              </Button>
            </>
          }
        >
          <p>{session.title}</p>
        </Modal>
      )}
    </div>
  );
}

function ApprovalContent({ approval }: { approval: AgentApproval }) {
  const args =
    approval.arguments && typeof approval.arguments === "object"
      ? (approval.arguments as Record<string, unknown>)
      : {};
  if (typeof args.command === "string") return <pre>{args.command}</pre>;
  if (typeof args.path === "string" && typeof args.content === "string")
    return (
      <div className="agent-change-preview">
        <strong>{args.path}</strong>
        <span>New file content</span>
        <pre>{args.content}</pre>
      </div>
    );
  if (
    typeof args.path === "string" &&
    typeof args.oldText === "string" &&
    typeof args.newText === "string"
  )
    return (
      <div className="agent-change-preview">
        <strong>{args.path}</strong>
        <span>Replace this text</span>
        <pre>{args.oldText}</pre>
        <span>With</span>
        <pre>{args.newText}</pre>
      </div>
    );
  if (typeof args.url === "string") return <pre>{args.url}</pre>;
  if (typeof args.query === "string") return <pre>{args.query}</pre>;
  return <pre>{approvalPreview(approval)}</pre>;
}

function Message({
  message,
  streaming,
  onCopy,
}: {
  message: AgentMessage;
  streaming?: boolean;
  onCopy: (text: string) => void;
}) {
  if (message.role === "tool")
    return (
      <details className="agent-tool-result">
        <summary>
          <Icon name="terminal" />
          <span>{humanTool(message.toolName || "Tool result")}</span>
          <span className="agent-result-hint">Show result</span>
          <Icon name="chevronDown" />
        </summary>
        <pre>{message.content}</pre>
      </details>
    );
  return (
    <article className={`agent-message ${message.role}`}>
      {message.reasoning && (
        <details
          className="agent-reasoning"
          open={streaming && !message.content}
        >
          <summary>Reasoning</summary>
          <div>{message.reasoning}</div>
        </details>
      )}
      {message.content && <Markdown text={message.content} onCopy={onCopy} />}
      {message.toolCalls?.map((tool) => (
        <div className="agent-tool-call" key={tool.id}>
          <Icon name="bolt" />
          <span>{humanTool(tool.name)}</span>
          <details>
            <summary>Arguments</summary>
            <pre>{tool.arguments}</pre>
          </details>
        </div>
      ))}
      {!streaming && message.content && (
        <div className="agent-message-actions">
          <Button
            small
            icon="copy"
            ariaLabel={
              message.role === "user" ? "Copy your message" : "Copy response"
            }
            title="Copy message"
            onClick={() => onCopy(message.content)}
          />
        </div>
      )}
    </article>
  );
}

// Render model output as text/React nodes. HTML is never interpreted, and links
// cannot execute scripts or navigate the privileged WebView away from the app.
export function Markdown({
  text,
  onCopy,
}: {
  text: string;
  onCopy: (text: string) => void;
}) {
  const blocks = text.split(/```([^\n`]*)\n([\s\S]*?)(?:```|$)/g);
  const result: ReactNode[] = [];
  for (let index = 0; index < blocks.length; index += 3) {
    const prose = blocks[index];
    if (prose)
      result.push(
        <div className="agent-prose" key={`text-${index}`}>
          {prose.split(/\n\s*\n/).map((paragraph, part) => {
            const heading = paragraph.match(/^(#{1,4})\s+(.+)$/);
            if (heading) return <h3 key={part}>{inline(heading[2])}</h3>;
            return <p key={part}>{inline(paragraph)}</p>;
          })}
        </div>
      );
    if (blocks[index + 2] !== undefined) {
      const code = blocks[index + 2];
      result.push(
        <div className="agent-code" key={`code-${index}`}>
          <div>
            <span>{blocks[index + 1] || "Code"}</span>
            <Button small icon="copy" onClick={() => onCopy(code)}>
              Copy
            </Button>
          </div>
          <pre>
            <code>{code}</code>
          </pre>
        </div>
      );
    }
  }
  return <div className="agent-markdown">{result}</div>;
}
function inline(text: string): ReactNode[] {
  const matcher =
    /(`[^`\n]+`|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\))/g;
  return text.split(matcher).map((part, index) => {
    if (part.startsWith("`") && part.endsWith("`"))
      return <code key={index}>{part.slice(1, -1)}</code>;
    if (part.startsWith("**") && part.endsWith("**"))
      return <strong key={index}>{part.slice(2, -2)}</strong>;
    const link = part.match(/^\[([^\]]+)\]\((.+)\)$/);
    const safe = link && safeExternalUrl(link[2]);
    if (link && safe)
      return (
        <a href={safe} key={index} target="_blank" rel="noopener noreferrer">
          {link[1]}
        </a>
      );
    return part;
  });
}
