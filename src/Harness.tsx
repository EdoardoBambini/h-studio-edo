import { useCallback, useEffect, useRef, useState } from "react";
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
  toolEventLabel,
  sessionLabel,
  verifyPermissionChange,
} from "./lib/agent";
import { resolveModelContext } from "./lib/modelContext";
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
import { ChatModelPicker } from "./ChatModelPicker";
import { ContextUsage } from "./ContextUsage";
import { Disclosure } from "./Disclosure";
import { ChatMarkdown, containMessageSelection } from "./ChatMarkdown";
import { AgentModelDialog } from "./AgentModelDialog";
import { RunnerControls } from "./RunnerControls";
import { ChatSessionMenu } from "./ChatSessionMenu";
import type { AgentExternalModel, AgentExternalModelInput } from "./lib/agent";
export { ChatMarkdown as Markdown } from "./ChatMarkdown";
import "./harness.css";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);
// Keep unsent session drafts when moving to another page in the desktop app.
const SESSION_DRAFTS = new Map<string, string>();
const FEATURES = [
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
  runner,
  runnerService,
  runnerOperation,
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
  runner?: import("./lib/types").AppSnapshot["runner"] | null;
  runnerService?: import("./lib/types").SystemServiceStatus | null;
  runnerOperation?: "starting" | "stopping" | null;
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
  const deletedChats = useRef(new Set<string>());
  const listEpoch = useRef(0);
  const [externalModels, setExternalModels] = useState<AgentExternalModel[]>(
    []
  );
  const [modelDialogOpen, setModelDialogOpen] = useState(false);
  const [editingModel, setEditingModel] = useState<AgentExternalModel | null>(
    null
  );
  const [chatMenu, setChatMenu] = useState<{
    id: string;
    x: number;
    y: number;
  } | null>(null);
  const [renameChat, setRenameChat] = useState<AgentSession | null>(null);
  const [renameTitle, setRenameTitle] = useState("");
  const [deleteChat, setDeleteChat] = useState<AgentSession | null>(null);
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
  const [turnNotice, setTurnNotice] = useState<string | null>(null);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [projectOpen, setProjectOpen] = useState(false);
  const [project, setProject] = useState("");
  const [systemPromptDraft, setSystemPromptDraft] = useState("");
  useEffect(() => {
    setSystemPromptDraft(session?.config.systemPrompt || "");
  }, [session?.id, session?.config.systemPrompt]);
  const [fullAccessConfirm, setFullAccessConfirm] = useState(false);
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
  const externalModel = externalModels.find(
    (item) => item.id === session?.externalModelId
  );
  const usesExternal = !!session?.externalModelId;
  const profile = usesExternal
    ? undefined
    : profiles.find((item) => item.apiAlias === session?.profileAlias);
  const model = library.find((item) => item.path === profile?.modelPath);
  const context = usesExternal
    ? externalModel?.contextTokens || null
    : profile
    ? resolveModelContext(profile, settings.contextSize, model)
    : null;
  const modelAvailable = usesExternal ? !!externalModel : !!profile;
  const nativeToolsReady =
    !!session &&
    [
      session.config.projectFiles,
      session.config.editFiles,
      session.config.shell,
      session.config.internet,
    ].every((value) => value === true);
  const canInfer =
    nativeToolsReady && (usesExternal ? !!externalModel : running && !!profile);
  const refreshModels = useCallback(async () => {
    if (native) setExternalModels(await api.agentExternalModels());
  }, [native]);

  const refreshList = useCallback(async () => {
    if (!native) return;
    const epoch = ++listEpoch.current;
    const received = await api.agentSessions();
    if (epoch !== listEpoch.current) return;
    const list = received.filter((item) => !deletedChats.current.has(item.id));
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
    if (native) {
      void refreshList().catch(report);
      void refreshModels().catch(report);
    }
  }, [native, refreshList, refreshModels, report]);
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
    setTurnNotice(null);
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
      if (
        event.kind === "delta" ||
        event.kind === "reasoning" ||
        event.kind === "tool_delta"
      ) {
        if (!streamTimer)
          streamTimer = setTimeout(() => {
            streamTimer = undefined;
            void refreshSession(event.sessionId, false).catch(report);
          }, 120);
        setWorkingLabel(
          event.kind === "reasoning"
            ? "Thinking"
            : event.kind === "tool_delta"
            ? "Preparing a tool call"
            : "Responding"
        );
      } else if (event.kind === "notice") {
        if (event.text && !event.text.startsWith("Context limit is unknown."))
          setTurnNotice(event.text);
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
            setWorkingLabel(toolEventLabel(event.text));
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

  const copyMessage = useCallback(
    (value: string) => {
      void navigator.clipboard
        .writeText(value)
        .catch((error) => onNotify(errorText(error), true));
    },
    [onNotify]
  );

  const operation = async (work: () => Promise<void>) => {
    if (gate.current) return false;
    gate.current = true;
    setBusy(true);
    setError(null);
    try {
      await work();
      return true;
    } catch (error) {
      report(error);
      return false;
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
          : profiles[0]?.apiAlias || "",
        session?.externalModelId ||
          (!profiles.length ? externalModels[0]?.id || null : null)
      );
      setSessions((current) => [created, ...current]);
      setSelected(created.id);
      setToolsOpen(false);
    });
  const configure = (
    patch: Partial<AgentConfig>,
    alias = session?.profileAlias,
    projectDirectory?: string,
    externalModelId: string | null = session?.externalModelId || null
  ) => {
    if (!session || isWorking) return Promise.resolve(false);
    const id = session.id;
    return operation(async () => {
      const saved = await api.agentConfigure(
        id,
        alias || "",
        {
          ...session.config,
          ...patch,
        },
        projectDirectory,
        externalModelId
      );
      verifyPermissionChange(saved, patch.permissionMode);
      if ((saved.externalModelId || null) !== externalModelId)
        throw Error(
          "The desktop process did not apply the model selection. Rebuild and restart Llama Deck."
        );
      if (
        patch.systemPrompt !== undefined &&
        (saved.config.systemPrompt ?? "") !== patch.systemPrompt
      ) {
        throw new Error(
          "The desktop process did not save the system prompt. Rebuild and restart Llama Deck."
        );
      }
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
        project,
        session.externalModelId || null
      );
      if (selectedRef.current === id) setSession(saved);
      setProjectOpen(false);
      await refreshSession(id);
    });
  };
  const send = () => {
    if (!session || !text.trim() || isWorking || busy || !canInfer) return;
    const submitted = text;
    const id = session.id;
    setTurnNotice(null);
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
      {session && !nativeToolsReady && (
        <Notice tone="warning">
          This desktop process uses an older tool configuration. Rebuild and
          restart Llama Deck to enable file, terminal and internet tools.
        </Notice>
      )}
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
      {
        <div className={`agent-workspace ${sidebarOpen ? "with-sidebar" : ""}`}>
          {sidebarOpen && (
            <aside
              className="agent-sessions"
              id="agent-session-sidebar"
              aria-label="Chats"
            >
              <Button
                icon="plus"
                disabled={!native || busy}
                disabledReason={
                  !native
                    ? "Open the desktop app to chat."
                    : "Wait for the current action."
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
                    onContextMenu={(event) => {
                      event.preventDefault();
                      setChatMenu({
                        id: item.id,
                        x: event.clientX,
                        y: event.clientY,
                      });
                    }}
                    onKeyDown={(event) => {
                      if (
                        event.key === "ContextMenu" ||
                        (event.shiftKey && event.key === "F10")
                      ) {
                        event.preventDefault();
                        const bounds =
                          event.currentTarget.getBoundingClientRect();
                        setChatMenu({
                          id: item.id,
                          x: bounds.left + 12,
                          y: bounds.bottom,
                        });
                      }
                    }}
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
                    <Button icon="plus" disabled={!native} onClick={create}>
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
                                ? "Ask a question or describe a task for this project."
                                : "Ask a question or describe a task. Add a project to set the working folder."}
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
                          <Disclosure
                            className="agent-compaction"
                            summary={
                              <>
                                <Icon name="layers" />
                                Earlier context compacted
                              </>
                            }
                          >
                            <pre>{session.contextSummary}</pre>
                          </Disclosure>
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
                            onCopy={copyMessage}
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
                        {turnNotice && (
                          <Notice tone="warning">{turnNotice}</Notice>
                        )}
                        {session.lastError &&
                          session.lastError !== "Cancelled" && (
                            <Notice tone="warning">{session.lastError}</Notice>
                          )}
                      </div>
                    </div>
                    <div className="agent-composer-wrap">
                      <div className="agent-composer">
                        {!modelAvailable &&
                          (session.externalModelId || session.profileAlias) && (
                            <Notice tone="warning">
                              This model is unavailable. Choose another model
                              below.
                            </Notice>
                          )}
                        <div className="agent-composer-model-row">
                          <Tooltip
                            content={
                              session.projectDirectory ||
                              "Choose a project folder."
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
                              {estimate?.tools.length || ""}
                            </span>
                          </Button>
                          {!running && (
                            <div className="agent-composer-runner">
                              <RunnerControls
                                runner={
                                  runner ||
                                  ({
                                    state: "stopped",
                                    active: false,
                                  } as import("./lib/types").AppSnapshot["runner"])
                                }
                                service={runnerService}
                                native={native}
                                busy={runnerBusy}
                                operation={runnerOperation}
                                onToggle={onStartRunner}
                              />
                            </div>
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
                            <ChatModelPicker
                              options={[
                                ...profiles.map((item) => {
                                  const data = library.find(
                                    (model) => model.path === item.modelPath
                                  );
                                  return {
                                    alias: item.apiAlias,
                                    label: profileLabel(item),
                                    source: "internal" as const,
                                    efforts:
                                      data?.capabilities
                                        ?.reasoningEffortLevels || [],
                                    defaultEffort:
                                      data?.capabilities
                                        ?.reasoningEffortDefault,
                                  };
                                }),
                                ...externalModels.map((item) => ({
                                  alias: `external:${item.id}`,
                                  label: item.displayName,
                                  source: "external" as const,
                                  efforts: item.reasoningEffortLevels || [],
                                })),
                              ]}
                              value={
                                session.externalModelId
                                  ? `external:${session.externalModelId}`
                                  : session.profileAlias
                              }
                              effort={session.config.reasoningEffort}
                              disabled={busy || isWorking}
                              onAddModel={() => {
                                setEditingModel(null);
                                setModelDialogOpen(true);
                              }}
                              onSelect={(alias, effort) => {
                                const external = externalModels.find(
                                  (item) => `external:${item.id}` === alias
                                );
                                void configure(
                                  { reasoningEffort: effort },
                                  external ? session.profileAlias : alias,
                                  undefined,
                                  external?.id || null
                                );
                              }}
                            />
                            <span className="agent-permission-select">
                              <Select
                                aria-label="Tool permissions"
                                className="chat-permission-trigger"
                                menuClassName="chat-permission-menu"
                                fitContent
                                value={session.config.permissionMode || "ask"}
                                disabled={busy || isWorking}
                                onChange={(event) =>
                                  event.target.value === "fullAccess"
                                    ? (setError(null),
                                      setFullAccessConfirm(true))
                                    : configure({ permissionMode: "ask" })
                                }
                              >
                                <option value="ask">Ask for approval</option>
                                <option value="fullAccess">Full access</option>
                              </Select>
                            </span>
                          </div>
                          <ContextUsage
                            context={context}
                            estimate={estimate}
                            usage={session.usage}
                            draft={text}
                          />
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
                                busy || !text.trim() || !native || !canInfer
                              }
                              disabledReason={
                                !usesExternal && !running
                                  ? "Start the runner or select an external model"
                                  : !nativeToolsReady
                                  ? "Rebuild and restart the desktop app."
                                  : !modelAvailable
                                  ? "Select a model."
                                  : "Enter a message."
                              }
                              busy={busy}
                              onClick={send}
                            />
                          )}
                        </div>
                      </div>
                    </div>
                  </div>
                  {toolsOpen && (
                    <Modal
                      title="Tools & instructions"
                      description="Tools, skills and instructions for this chat."
                      onClose={() => setToolsOpen(false)}
                      footer={
                        <Button
                          icon="trash"
                          variant="danger"
                          disabled={busy || isWorking}
                          disabledReason="Stop the current turn before deleting this chat."
                          onClick={() => {
                            setToolsOpen(false);
                            setDeleteChat(session);
                          }}
                        >
                          Delete chat
                        </Button>
                      }
                    >
                      <div className="agent-tools">
                        {error && <Notice tone="warning">{error}</Notice>}
                        {externalModel && (
                          <section className="agent-model-connection">
                            <div>
                              <strong>{externalModel.displayName}</strong>
                              <small>
                                {externalModel.providerName} ·{" "}
                                {externalModel.baseUrl}
                              </small>
                            </div>
                            <Button
                              small
                              icon="settings"
                              disabled={busy || isWorking}
                              disabledReason="Stop this turn before changing its connection."
                              onClick={() => {
                                setToolsOpen(false);
                                setEditingModel(externalModel);
                                setModelDialogOpen(true);
                              }}
                            >
                              Edit connection
                            </Button>
                          </section>
                        )}
                        <div className="agent-tools-cost">
                          <span>Added instructions</span>
                          <strong>
                            {estimate?.exact ? "" : "≈"}
                            {number(estimate?.totalOverheadTokens)} tokens
                          </strong>
                        </div>
                        <p className="agent-small">
                          Tool results and skills loaded later add their own
                          tokens.{" "}
                          {session.config.permissionMode === "fullAccess"
                            ? "Full access: files, commands and internet requests run without approval."
                            : "Reads, project edits and sandboxed commands run directly. Other changes, unrestricted commands and internet requests ask for approval."}
                        </p>
                        <Field
                          label="System prompt"
                          help={
                            isWorking
                              ? "Stop this turn before changing the system prompt."
                              : "Applies from the next message in this chat. Leave empty to use the app default."
                          }
                        >
                          <textarea
                            className="text-input agent-system-prompt"
                            aria-label="System prompt"
                            rows={6}
                            value={systemPromptDraft}
                            disabled={busy || isWorking}
                            placeholder="Enter instructions for the model…"
                            onChange={(event) =>
                              setSystemPromptDraft(event.target.value)
                            }
                          />
                          {systemPromptDraft !==
                            (session.config.systemPrompt || "") && (
                            <div className="inline-actions agent-system-prompt-actions">
                              <Button
                                small
                                disabled={busy}
                                onClick={() =>
                                  setSystemPromptDraft(
                                    session.config.systemPrompt || ""
                                  )
                                }
                              >
                                Cancel
                              </Button>
                              <Button
                                small
                                variant="primary"
                                busy={busy}
                                disabled={
                                  busy ||
                                  isWorking ||
                                  new TextEncoder().encode(systemPromptDraft)
                                    .length > 65536
                                }
                                disabledReason={
                                  isWorking
                                    ? "Stop this turn first."
                                    : "System prompt must be at most 64 KiB."
                                }
                                onClick={() =>
                                  void configure({
                                    systemPrompt: systemPromptDraft.trim()
                                      ? systemPromptDraft
                                      : "",
                                  })
                                }
                              >
                                Save system prompt
                              </Button>
                            </div>
                          )}
                        </Field>
                        {FEATURES.map((feature) => (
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
                              <p>{feature.detail}</p>
                            </div>
                            <Switch
                              label={feature.label}
                              checked={session.config[feature.key]}
                              disabled={busy || isWorking}
                              disabledReason="Stop this turn before changing its tools."
                              onChange={() =>
                                configure({
                                  [feature.key]: !session.config[feature.key],
                                })
                              }
                            />
                          </div>
                        ))}
                        <div className="agent-token-breakdown">
                          <div>
                            <span>Core instructions</span>
                            <strong>
                              {estimate?.exact ? "" : "≈"}
                              {number(estimate?.coreTokens)}
                            </strong>
                          </div>
                          <div>
                            <span>Tool definitions</span>
                            <strong>
                              {estimate?.exact ? "" : "≈"}
                              {number(estimate?.toolTokens)}
                            </strong>
                          </div>
                          <div>
                            <span>Skill index</span>
                            <strong>
                              {estimate?.exact ? "" : "≈"}
                              {number(estimate?.skillIndexTokens)}
                            </strong>
                          </div>
                          {!!estimate?.templateTokens && (
                            <div>
                              <span>Chat template</span>
                              <strong>
                                {estimate.exact ? "" : "≈"}
                                {number(estimate.templateTokens)}
                              </strong>
                            </div>
                          )}
                          <div>
                            <span>Conversation before next message</span>
                            <strong>
                              {estimate?.exact ? "" : "≈"}
                              {number(estimate?.conversationTokens)}
                            </strong>
                          </div>
                        </div>
                        {estimate?.method && (
                          <p className="agent-small agent-estimate-method">
                            {estimate.method}
                          </p>
                        )}
                        <Disclosure
                          className="agent-tool-settings"
                          summary="Web search provider"
                        >
                          <p className="agent-small">
                            Searches use Exa without an API key, subject to its
                            public limits. Each query is sent to the provider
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
                              aria-label="SearXNG HTTPS address (optional)"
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
                            onClick={() => configure({ searxngUrl: searchUrl })}
                          >
                            Apply search provider
                          </Button>
                        </Disclosure>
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
                                        config,
                                        undefined,
                                        session.externalModelId || null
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
      }
      {modelDialogOpen && (
        <AgentModelDialog
          initial={editingModel}
          onRemove={async (id) => {
            await api.agentDeleteExternalModel(id);
            await refreshModels();
          }}
          onClose={() => {
            setModelDialogOpen(false);
            setEditingModel(null);
          }}
          onSave={async (input: AgentExternalModelInput) => {
            const saved = await api.agentSaveExternalModel(input);
            await refreshModels();
            if (session && !isWorking) {
              const selected = await configure(
                { reasoningEffort: null },
                session.profileAlias,
                undefined,
                saved.id
              );
              if (!selected)
                onNotify(
                  "The connection was saved. Select its model from the menu to continue.",
                  true
                );
            }
            return saved;
          }}
        />
      )}
      {chatMenu && (
        <ChatSessionMenu
          x={chatMenu.x}
          y={chatMenu.y}
          busy={busy}
          active={agentIsWorking(
            sessions.find((item) => item.id === chatMenu.id)?.status
          )}
          onClose={() => setChatMenu(null)}
          onRename={() => {
            const item = sessions.find((item) => item.id === chatMenu.id);
            setChatMenu(null);
            if (item) {
              setRenameChat(item);
              setRenameTitle(item.title);
            }
          }}
          onDelete={() => {
            const item = sessions.find((item) => item.id === chatMenu.id);
            setChatMenu(null);
            if (item) setDeleteChat(item);
          }}
        />
      )}
      {renameChat && (
        <Modal
          title="Rename chat"
          onClose={() => {
            if (!busy) setRenameChat(null);
          }}
          footer={
            <>
              <Button disabled={busy} onClick={() => setRenameChat(null)}>
                Cancel
              </Button>
              <Button
                variant="primary"
                busy={busy}
                disabled={busy || !renameTitle.trim()}
                onClick={() =>
                  void operation(async () => {
                    const saved = await api.agentRename(
                      renameChat.id,
                      renameTitle.trim()
                    );
                    setSessions((items) =>
                      items.map((item) => (item.id === saved.id ? saved : item))
                    );
                    if (selectedRef.current === saved.id) setSession(saved);
                    setRenameChat(null);
                  })
                }
              >
                Save
              </Button>
            </>
          }
        >
          <Field label="Chat name">
            <input
              className="text-input"
              aria-label="Chat name"
              autoFocus
              maxLength={160}
              value={renameTitle}
              disabled={busy}
              onChange={(event) => setRenameTitle(event.target.value)}
            />
          </Field>
        </Modal>
      )}
      {projectOpen && session && (
        <Modal
          title={session.projectDirectory ? "Change project" : "Add a project"}
          description="Choose the working folder for this chat."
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
                placeholder="No project selected"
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
            In Ask for approval mode, edits inside this folder and sandboxed
            project commands can run without asking. Changes outside it need
            approval.
          </p>
        </Modal>
      )}
      {fullAccessConfirm && session && (
        <Modal
          className="permission-dialog"
          title="Enable full access?"
          description="Run file, terminal and internet tools without approval in this chat."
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
                onClick={async () => {
                  if (await configure({ permissionMode: "fullAccess" }))
                    setFullAccessConfirm(false);
                }}
              >
                Enable full access
              </Button>
            </>
          }
        >
          <p>
            The agent can read and change files across this computer, execute
            commands and access the internet with your account’s OS permissions.
          </p>
          {error && <Notice tone="warning">{error}</Notice>}
        </Modal>
      )}
      {deleteChat && (
        <Modal
          title="Delete this chat?"
          description="Permanently delete this chat and its history. This cannot be undone."
          onClose={() => {
            if (!busy) setDeleteChat(null);
          }}
          footer={
            <>
              <Button disabled={busy} onClick={() => setDeleteChat(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                busy={busy}
                disabled={agentIsWorking(deleteChat.status)}
                disabledReason="Stop this chat’s current turn before deleting it."
                onClick={() =>
                  void operation(async () => {
                    const id = deleteChat.id;
                    await api.agentDelete(id);
                    deletedChats.current.add(id);
                    ++listEpoch.current;
                    drafts.current.delete(id);
                    if (draftSession.current === id) {
                      draftSession.current = null;
                      textRef.current = "";
                      setText("");
                    }
                    if (selectedRef.current === id) {
                      selectedRef.current = null;
                      ++refreshEpoch.current;
                      setSelected(null);
                      setSession(null);
                      setEstimate(null);
                      setApproval(null);
                    }
                    setDeleteChat(null);
                    setSessions((items) =>
                      items.filter((item) => item.id !== id)
                    );
                    await refreshList();
                  })
                }
              >
                Delete chat
              </Button>
            </>
          }
        >
          <p>{deleteChat.title}</p>
        </Modal>
      )}
    </div>
  );
}

export function ApprovalContent({ approval }: { approval: AgentApproval }) {
  const args =
    approval.arguments && typeof approval.arguments === "object"
      ? (approval.arguments as Record<string, unknown>)
      : {};
  if (typeof args.command === "string")
    return (
      <div className="agent-change-preview">
        {typeof args.workingDirectory === "string" && (
          <>
            <span>Working directory</span>
            <strong>{args.workingDirectory}</strong>
          </>
        )}
        <pre>{args.command}</pre>
      </div>
    );
  if (typeof args.path === "string" && typeof args.content === "string")
    return (
      <div className="agent-change-preview">
        <strong>{args.path}</strong>
        <span>
          {typeof args.expectedContent === "string"
            ? "Updated file content"
            : "New file content"}
        </span>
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
      <Disclosure
        className="agent-tool-result"
        summary={
          <>
            <Icon name="terminal" />
            <span>{humanTool(message.toolName || "Tool result")}</span>
          </>
        }
      >
        <pre>{message.content}</pre>
      </Disclosure>
    );
  return (
    <article
      className={`agent-message ${message.role}`}
      onMouseDown={containMessageSelection}
    >
      {message.reasoning && (
        <Disclosure
          className="agent-reasoning"
          summary="Reasoning"
          open={streaming && !message.content}
        >
          <ChatMarkdown text={message.reasoning} onCopy={onCopy} />
        </Disclosure>
      )}
      {message.content && (
        <ChatMarkdown text={message.content} onCopy={onCopy} />
      )}
      {message.toolCalls?.map((tool) => (
        <div className="agent-tool-call" key={tool.id}>
          <Icon name="bolt" />
          <span>{humanTool(tool.name)}</span>
          <Disclosure summary="Arguments">
            <pre>{tool.arguments}</pre>
          </Disclosure>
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
