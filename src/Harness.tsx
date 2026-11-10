import { IMAGE_PROFILE_PREFIX, LEGACY_IMAGE_MODEL_PREFIX, resolveImageProfile } from "./lib/imageProfiles";
import { ActivityIndicator } from "./ActivityIndicator";
import { ToolIcon } from "./ToolIcon";
import { groupChatSessions } from "./lib/chatSidebar";
import { markChatRead, updateChatIndicators, useChatIndicators } from "./lib/chatIndicators";
import { BrandMark } from "./BrandMark";
import { supportedReasoningEffort } from "./lib/modelReasoning";
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
import { api, listenAgentEvents } from "./lib/bridge";
import { copyText } from "./lib/remoteChatTransport";
import { Tooltip } from "./Tooltip";
import type { Settings, ScannedModel, BootIssue, ImageCatalogEntry } from "./lib/types";
import type {
  AgentApproval,
  AgentConfig,
  AgentEstimate,
  AgentEvent,
  ActiveWork,
  AgentSession,
} from "./lib/agent";
import {
  agentIsWorking,
  approvalPreview,
  toolEventLabel,
  sessionLabel,
  verifyPermissionChange,
} from "./lib/agent";
import { isAutoContext, resolveModelContext } from "./lib/modelContext";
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
  bytes,
  number,
} from "./ui";
import { ChatModelPicker } from "./ChatModelPicker";
import { ContextUsage } from "./ContextUsage";
import { Disclosure } from "./Disclosure";
import { ChatTranscript } from "./ChatTranscript";
import { AgentModelDialog } from "./AgentModelDialog";
import { Presence } from "./Presence";
import { RunnerControls } from "./RunnerControls";
import { ChatSessionMenu } from "./ChatSessionMenu";
import type { AgentExternalModel, AgentExternalModelInput } from "./lib/agent";
export { ChatMarkdown as Markdown } from "./ChatMarkdown";
import "./workspaces.css";
import "./harness.css";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);
// Keep unsent session drafts when moving to another page in the desktop app.
const SESSION_DRAFTS = new Map<string, string>();
const SESSION_ATTACHMENTS = new Map<string, File[]>();
const SESSION_SCROLL = new Map<string, {top: number; atBottom: boolean}>();
const PROJECT_EXPANSION = new Map<string, boolean>();
const NEW_CHAT_KEY = "__new_chat__";
let pendingChatDraft: AgentSession | null = null;
const MAX_ATTACHMENT_BYTES = 10 * 1024 * 1024;
const MAX_ATTACHMENTS = 6;
const isPhoto = (file: File) => file.type.startsWith("image/") || /\.(png|jpe?g|webp|gif|heic|heif|bmp|avif|tiff?|svg)$/i.test(file.name);
const isImageEditInput = (file: File) => ["image/png", "image/jpeg"].includes(file.type) || /\.(png|jpe?g)$/i.test(file.name);
function attachmentUpload(file: File) {
  return new Promise<{fileName: string; dataBase64: string}>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(`Could not read ${file.name}.`));
    reader.onload = () => {
      const url = String(reader.result || "");
      const dataBase64 = url.slice(url.indexOf(",") + 1);
      if (!dataBase64) reject(new Error(`Could not read ${file.name}.`));
      else resolve({fileName: file.name, dataBase64});
    };
    reader.readAsDataURL(file);
  });
}
let preferDraft = false;
const FEATURES = [
  { key: "projectFiles", label: "Read files", detail: "List, read, search and attach files on this computer.", icon: "folder" },
  { key: "editFiles", label: "Edit files", detail: "Create and edit files using the selected permissions.", icon: "edit" },
  { key: "shell", label: "Terminal", detail: "Run commands using the selected permissions.", icon: "terminal" },
  { key: "internet", label: "Internet", detail: "Search the web and read pages.", icon: "globe" },
  { key: "integrations", label: "Plugins", detail: "Use tools from enabled plugins on this computer.", icon: "plug" },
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
  onRefreshRunner,
  runner,
  runnerService,
  runnerOperation,
  onNotify,
  sidebarOpen = true,
  onDiscover,
  onEditInternalModel,
  internalProfileEditBlockedReason,
  onChatRemotely,
  remote = false,
  externalModelsSnapshot,
  remoteDeviceName,
  deviceName,
  remoteControlsRef,
  onRemoteViewChange,
  runnerModels,
  imageModels = [],
  imageRuntimeReady = false,
  onManageIntegrations,
  navigationSessionId,
  onNavigateSession,
  newChatRequest,
  onNewChatRequestHandled,
}: {
  onManageIntegrations?: (section: "skills" | "plugins") => void;
  navigationSessionId?: string | null;
  onNavigateSession?: (id: string | null) => void;
  newChatRequest?: {id: number; text: string} | null;
  onNewChatRequestHandled?: (id: number) => void;
  remoteDeviceName?: string;
  deviceName?: string;
  remoteControlsRef?: import("react").Ref<{newChat: () => void}>;
  onRemoteViewChange?: (view: {title: string; project: string; canCreate: boolean}) => void;
  runnerModels?: import("./lib/types").RunnerModel[];
  imageModels?: ImageCatalogEntry[];
  imageRuntimeReady?: boolean;
  onDiscover?: () => void;
  onEditInternalModel?: (alias: string) => void;
  internalProfileEditBlockedReason?: string;
  onChatRemotely?: () => void;
  remote?: boolean;
  externalModelsSnapshot?: AgentExternalModel[];
  sidebarOpen?: boolean;
  native: boolean;
  settings: Settings;
  library: ScannedModel[];
  running: boolean;
  runnerBusy: boolean;
  onRefreshRunner?: () => void | Promise<void>;
  runner?: import("./lib/types").AppSnapshot["runner"] | null;
  runnerService?: import("./lib/types").SystemServiceStatus | null;
  runnerOperation?: "starting" | "stopping" | null;
  onNotify: (text: string, error?: boolean) => void;
}) {
  const profiles = settings.modelProfiles.filter((profile) => profile.enabled);
  const imageProfiles = (settings.imageProfiles ?? []).filter(profile => profile.enabled);
  const imageOptions = imageRuntimeReady ? imageProfiles.flatMap(profile => {
    const model = imageModels.find(item => item.id === profile.imageModelId && !item.repairNeeded);
    return model ? [{profile, model}] : [];
  }) : [];
  const profileLabel = (item: Pick<Settings["modelProfiles"][number], "id" | "apiAlias" | "name">) => {
    const label = item.name || item.apiAlias;
    const duplicate = [...profiles, ...imageProfiles].some(
      (other) =>
        other.id !== item.id && (other.name || other.apiAlias) === label
    );
    return duplicate ? `${label} · ${item.apiAlias}` : label;
  };
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [expandedProjects, setExpandedProjects] = useState<Record<string, boolean>>(() => Object.fromEntries(PROJECT_EXPANSION));
  const chatIndicators = useChatIndicators(native && remote);
  const deletedChats = useRef(new Set<string>());
  const listEpoch = useRef(0);
  const [externalModels, setExternalModels] = useState<AgentExternalModel[]>(
    []
  );
  useEffect(() => {
    if (externalModelsSnapshot) setExternalModels(externalModelsSnapshot);
  }, [externalModelsSnapshot]);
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
  const routeControlled = !remote && navigationSessionId !== undefined;
  const initialSessionPublished = useRef(false);
  const routeControlledRef = useRef(routeControlled);
  routeControlledRef.current = routeControlled;
  const [selected, setSelected] = useState<string | null>(() => routeControlled ? navigationSessionId ?? null : null);
  useEffect(() => {
    if (remote || routeControlled || !selected || initialSessionPublished.current) return;
    initialSessionPublished.current = true;
    onNavigateSession?.(selected);
  }, [remote, routeControlled, selected, onNavigateSession]);
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  const [savedSession, setSession] = useState<AgentSession | null>(null);
  const [pendingChat, setPendingChat] = useState<AgentSession | null>(pendingChatDraft);
  useEffect(() => { pendingChatDraft = pendingChat; }, [pendingChat]);
  const draftTemplate = useRef<AgentSession | null>(null);
  const draftMode = useRef(routeControlled ? !navigationSessionId : preferDraft);
  const defaultExternalModel = !pendingChat?.profileAlias && !profiles.length ? externalModels[0]?.id || null : null;
  const defaultImageProfile = imageOptions[0]?.profile;
  const session = selected ? savedSession : pendingChat && {
    ...pendingChat,
    profileAlias: pendingChat.profileAlias || profiles[0]?.apiAlias || (!defaultExternalModel && defaultImageProfile ? IMAGE_PROFILE_PREFIX + defaultImageProfile.apiAlias : ""),
    externalModelId: pendingChat.externalModelId || defaultExternalModel,
  };
  const selectedProject = selected ? session?.projectDirectory ?? sessions.find(item => item.id === selected)?.projectDirectory : undefined;
  useEffect(() => {
    if (!selectedProject) return;
    PROJECT_EXPANSION.set(selectedProject, true);
    setExpandedProjects(current => current[selectedProject] ? current : {...current, [selectedProject]: true});
  }, [selectedProject]);
  const [sendError, setSendError] = useState<string | null>(null);
  const [estimate, setEstimate] = useState<AgentEstimate | null>(null);
  const [approval, setApproval] = useState<AgentApproval | null>(null);
  const [busy, setBusy] = useState(false);
  const gate = useRef(false);
  const [loaded, setLoaded] = useState(!native);
  const [error, setError] = useState<string | null>(null);
  const [storageIssue, setStorageIssue] = useState<BootIssue | null>(null);
  const [text, setText] = useState(() => SESSION_DRAFTS.get(selected || NEW_CHAT_KEY) || "");
  const drafts = useRef(SESSION_DRAFTS);
  const draftSession = useRef<string | null>(null);
  const textRef = useRef(text);
  textRef.current = text;
  const [activeWork, setActiveWork] = useState<ActiveWork | null>(null);
  const [workingLabel, setWorkingLabel] = useState("Working");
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
  const [showScrollToBottom, setShowScrollToBottom] = useState(false);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const refreshEpoch = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const messageInput = useRef<HTMLTextAreaElement>(null);
  const [, updateAttachmentDraft] = useState(0);
  const attachmentKey = selected || NEW_CHAT_KEY;
  const attachments = SESSION_ATTACHMENTS.get(attachmentKey) || [];
  const saveAttachments = (key: string, files: File[]) => {
    if (files.length) SESSION_ATTACHMENTS.set(key, files);
    else SESSION_ATTACHMENTS.delete(key);
    updateAttachmentDraft(revision => revision + 1);
  };
  const isWorking = agentIsWorking(session?.status);
  useEffect(() => {
    const read = () => {
      if (session?.id === selected && !document.hidden && document.hasFocus()) markChatRead(session.id);
    };
    read();
    window.addEventListener("focus", read);
    document.addEventListener("visibilitychange", read);
    return () => { window.removeEventListener("focus", read); document.removeEventListener("visibilitychange", read); };
  }, [selected, session, chatIndicators]);

  const externalModel = externalModels.find(
    (item) => item.id === session?.externalModelId
  );
  const usesExternal = !!session?.externalModelId;
  const sessionAlias = session?.profileAlias || "";
  const usesImageModel = !usesExternal && (sessionAlias.startsWith(IMAGE_PROFILE_PREFIX) || sessionAlias.startsWith(LEGACY_IMAGE_MODEL_PREFIX));
  const imageProfile = usesImageModel ? resolveImageProfile(sessionAlias, imageProfiles) : undefined;
  const imageModel = imageModels.find(model => model.id === imageProfile?.imageModelId && !model.repairNeeded);
  const profile = usesExternal
    ? undefined
    : profiles.find((item) => item.apiAlias === session?.profileAlias);
  const showStartProvider = remote && !!(profile || imageProfile);
  const model = library.find((item) => item.path === profile?.modelPath);
  const autoContext = !!profile && isAutoContext(profile, settings.contextSize);
  const configuredContext = usesExternal
    ? externalModel?.contextTokens || null
    : profile
    ? resolveModelContext(profile, settings.contextSize, model)
    : null;
  const allocatedContext = session?.usage.contextUsageCurrent !== false ? session?.usage.contextLimitTokens : undefined;
  const residentContext = (alias: string) => {
    const size = runnerModels?.find(item => item.id === alias && ["loaded", "running"].includes(item.state))?.contextSize;
    return typeof size === "number" && size >= 512 ? size : null;
  };
  const context = (typeof allocatedContext === "number" && allocatedContext >= 512 ? allocatedContext : null)
    ?? (profile ? residentContext(profile.apiAlias) : null)
    ?? configuredContext;
  const modelAvailable = usesExternal ? !!externalModel : !!profile;
  const localImageInput = (projectorPath?: string | null) => !!projectorPath &&
    library.some(item => item.path === projectorPath && item.capabilities?.imageInput === true);
  const hasMessage = !!text.trim() || attachments.length > 0;
  const imageSendBlock = !usesImageModel ? undefined
    : !imageProfile ? "Select an enabled image API profile."
    : !imageModel ? "Download this model again or select another model."
    : !imageRuntimeReady ? "The image generation runtime is unavailable."
    : attachments.length && !imageModel.supportsEdit ? "This model uses text prompts. Remove the attachment or select an image editing model."
    : attachments.length > 1 || attachments.some(file => !isImageEditInput(file)) ? "Attach one PNG or JPEG to edit."
    : !text.trim() ? "Enter an image prompt." : undefined;
  const addAttachments = (files: File[]) => {
    const all = [...(SESSION_ATTACHMENTS.get(attachmentKey) || []), ...files];
    if (usesImageModel && (!imageModel?.supportsEdit || all.length > 1 || all.some(file => !isImageEditInput(file)))) {
      onNotify(imageModel?.supportsEdit ? "Attach one PNG or JPEG to edit." : "This model uses text prompts.", true);
      return;
    }
    if (all.length > MAX_ATTACHMENTS || all.reduce((total, file) => total + file.size, 0) > MAX_ATTACHMENT_BYTES) {
      onNotify("Attach up to six files totaling 10 MiB per message.", true);
      return;
    }
    if (files.some(file => file.size === 0)) { onNotify("Empty files cannot be attached.", true); return; }
    saveAttachments(attachmentKey, all);
  };
  const nativeToolsReady =
    !!session &&
    [
      session.config.projectFiles,
      session.config.editFiles,
      session.config.shell,
      session.config.internet,
    ].every((value) => typeof value === "boolean");
  const inferenceReady = running && !runnerBusy && !runnerOperation && ["ready", "running"].includes(runner?.state || "");
  const canInfer =
    usesImageModel ? inferenceReady && !imageSendBlock : nativeToolsReady && (usesExternal ? !!externalModel : inferenceReady && !!profile);
  const refreshModels = useCallback(async () => {
    if (native) setExternalModels(await api.agentExternalModels());
  }, [native]);
  const checkedModelMetadata = useRef(new Set<string>());
  const externalId = externalModel?.id;
  const externalVision = externalModel?.metadata?.capabilities?.imageInput;
  useEffect(() => {
    if (!native || !externalId || externalVision != null || checkedModelMetadata.current.has(externalId)) return;
    checkedModelMetadata.current.add(externalId);
    void api.agentRefreshExternalModel(externalId).then(refreshModels).catch(() => {});
  }, [native, externalId, externalVision, refreshModels]);

  const refreshList = useCallback(async () => {
    if (!native) return;
    const epoch = ++listEpoch.current;
    const received = await api.agentSessions();
    if (epoch !== listEpoch.current) return;
    const list = received.filter((item) => !deletedChats.current.has(item.id));
    updateChatIndicators(list);
    setSessions(list);
    setLoaded(true);
    setSelected((current) =>
      routeControlledRef.current ? current : draftMode.current ? null : current && list.some((item) => item.id === current)
        ? current
        : list[0]?.id || null
    );
    return list;
  }, [native]);
  const refreshSession = useCallback(
    async (id: string, includeEstimates = true, incremental = false) => {
      // A completion from another chat must not invalidate the request that
      // is opening the currently selected conversation.
      if (selectedRef.current !== id) return;
      const epoch = ++refreshEpoch.current;
      const previous = sessionRef.current;
      let start = -1;
      if (incremental && previous?.id === id) {
        for (let i = previous.messages.length - 1; i >= 0; i--) {
          const role = previous.messages[i].role;
          if (role === "user" || role === "tool") { start = i; break; }
        }
      }
      const anchor = previous?.messages[start]?.id;
      const values = await Promise.all([
        api.agentSession(id, anchor),
        api.agentPendingApproval(id),
      ]);
      if (selectedRef.current !== id || epoch !== refreshEpoch.current) return;
      const fresh = values[0];
      const boundary = anchor && previous && fresh.messages.length
        ? previous.messages.findIndex(message => message.id === fresh.messages[0].id)
        : -1;
      const merged = previous && boundary > 0
        ? {...fresh, contextSummary: previous.contextSummary, messages: [...previous.messages.slice(0, boundary), ...fresh.messages]}
        : fresh;
      setSession(merged);
      setApproval(values[1]);
      setSessions((current) =>
        current.map((item) => (item.id === id ? {...fresh, messages: [], contextSummary: "", toolIcons: undefined} : item))
      );
      if (includeEstimates) {
        const cost = await api.agentEstimate(id);
        if (selectedRef.current === id && epoch === refreshEpoch.current) {
          setEstimate(cost);
        }
      }
    },
    []
  );
  const report = useCallback((error: unknown) => {
    const text = errorText(error);
    setError(text);
    onNotify(text, true);
    if (native && !remote) void api.chatStorageAccess().then(report => setStorageIssue(report.issues[0] || null)).catch(() => {});
  }, [onNotify, native, remote]);
  useEffect(() => {
    if (!storageIssue || remote) return;
    let active = true;
    let pending = false;
    const refreshAccess = async () => {
      if (pending || document.hidden) return;
      pending = true;
      try {
        const report = await api.chatStorageAccess();
        if (active && !report.issues.length) {
          setStorageIssue(null);
          setError(null);
          await Promise.all([refreshList(), refreshModels()]);
          if (selectedRef.current) await refreshSession(selectedRef.current);
        }
      } catch { /* Keep the last confirmed access problem visible. */ }
      finally { pending = false; }
    };
    const timer = window.setInterval(() => void refreshAccess(), 4000);
    window.addEventListener("focus", refreshAccess);
    return () => { active = false; clearInterval(timer); window.removeEventListener("focus", refreshAccess); };
  }, [storageIssue, remote, refreshList, refreshModels, refreshSession]);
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
      void api.agentDraft().then(draft => {
        draftTemplate.current = draft;
        setPendingChat(current => current || draft);
      }).catch(report);
    }
  }, [native, refreshList, refreshModels, report]);
  useEffect(() => {
    if (!routeControlled) return;
    draftMode.current = preferDraft = !navigationSessionId;
    setSelected(navigationSessionId ?? null);
  }, [routeControlled, navigationSessionId]);
  useEffect(() => {
    if (draftSession.current)
      drafts.current.set(draftSession.current, textRef.current);
    draftSession.current = selected || NEW_CHAT_KEY;
    setText(drafts.current.get(selected || NEW_CHAT_KEY) || "");
    ++refreshEpoch.current;
    setSession(current => current?.id === selected ? current : null);
    setSendError(null);
    setActiveWork(null);
    setWorkingLabel("Working");
    setApproval(null);
    setEstimate(null);
    setError(null);
    autoScroll.current = true;
    setShowScrollToBottom(false);
    if (selected && native) void refreshSession(selected).catch(report);
  }, [selected, native, refreshSession, report]);
  useEffect(() => {
    setSearchUrl(session?.config.searxngUrl || "");
  }, [session?.id, session?.config.searxngUrl]);
  useEffect(() => {
    if (!native || selected || !pendingChat) return;
    let cancelled = false;
    const draft = {...pendingChat, profileAlias: session?.profileAlias || "", externalModelId: session?.externalModelId || null};
    void api.agentEstimate(null, draft)
      .then((cost) => { if (!cancelled) setEstimate(cost); })
      .catch(error => { if (!cancelled) report(error); });
    return () => { cancelled = true; };
  }, [native, selected, pendingChat, session?.profileAlias, session?.externalModelId, report]);
  useEffect(() => {
    if (!native || !selected) return;
    let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight || !agentIsWorking(sessionRef.current?.status)) return;
      inFlight = true;
      void refreshSession(selected, false, true)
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
    const queueRefresh = (id: string, full = false, reload = false) => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        void refreshSession(id, full, !reload).catch(report);
        if (full) void refreshList().catch(report);
      }, 70);
    };
    void listenAgentEvents((event: AgentEvent) => {
      if (event.kind === "session_changed") {
        void refreshModels().catch(report);
        void refreshList().then((items) => {
          const id = event.sessionId || selectedRef.current;
          if (id && id === selectedRef.current && items?.some((item) => item.id === id))
            void refreshSession(id, true).catch(report);
        }).catch(report);
        return;
      }
      if (selectedRef.current !== event.sessionId) {
        if (event.kind === "status" || event.kind === "error")
          void refreshList().catch(report);
        return;
      }
      if (
        event.kind === "delta" ||
        event.kind === "reasoning" ||
        event.kind === "tool_delta" ||
        event.kind === "context" || event.kind === "prompt_progress" || event.kind === "image_progress"
      ) {
        if (!streamTimer)
          streamTimer = setTimeout(() => {
            streamTimer = undefined;
            void refreshSession(event.sessionId, false, true).catch(report);
          }, 120);
        // Occupancy arrives independently of content or reasoning; preserve
        // the current work indicator while sharing the stream refresh batch.
        if (event.kind === "context" || event.kind === "image_progress") return;
        const kind = event.kind === "prompt_progress" ? "idle" : event.kind === "reasoning"
          ? "reasoning" : event.kind === "tool_delta" ? "tool" : "response";
        setActiveWork(current => current?.kind === kind ? current : {kind});
        if (event.kind === "prompt_progress") { setWorkingLabel("Loading"); return; }
        setWorkingLabel(
          event.kind === "reasoning"
            ? "Thinking"
            : event.kind === "tool_delta"
            ? "Preparing a tool call"
            : "Responding"
        );
      } else if (event.kind === "notice") {
        if (event.text && !event.text.startsWith("Context limit is unknown."))
          onNotify(event.text, true);
      } else if (event.kind === "approval") {
        setApproval(event.approval || null);
        setWorkingLabel("Waiting for approval");
        queueRefresh(event.sessionId);
      } else {
        if (
          [
            "tool_start",
            "integration_setup_waiting",
            "tool_result",
            "usage",
            "compaction",
            "compaction_start",
            "model_loading",
            "model_ready",
            "status",
          ].includes(event.kind)
        ) {
          clearTimeout(streamTimer);
          streamTimer = undefined;
          if (event.kind === "tool_start") {
            setWorkingLabel(toolEventLabel(event.text));
            let callId: string | undefined;
            try { const value = JSON.parse(event.text || "{}"); if (typeof value.id === "string") callId = value.id; } catch { /* Older event payload. */ }
            setActiveWork({kind: "tool", callId});
          }
          if (event.kind === "integration_setup_waiting") setWorkingLabel("Waiting for integration setup");
          if (event.kind === "tool_result" || event.kind === "usage") setActiveWork({kind: "idle"});
          if (event.kind === "compaction_start") {
            setWorkingLabel("Compacting conversation");
            setActiveWork({kind: "idle"});
          }
          if (event.kind === "compaction") setWorkingLabel("Working");
          if (event.kind === "model_loading") { setWorkingLabel("Loading model"); setActiveWork({kind: "idle"}); }
          if (event.kind === "model_ready") { setWorkingLabel("Working"); void refreshModels().catch(report); }
          const finished =
            event.kind === "status" &&
            ["finished", "cancelled"].includes(event.text || "");
          if (finished) setActiveWork(null);
          if (event.kind === "status" && event.text === "running") setWorkingLabel("Working");
          queueRefresh(
            event.sessionId,
            finished || ["compaction", "usage", "tool_result"].includes(event.kind),
            finished
          );
        }
        if (event.kind === "error" && event.text !== "Cancelled") {
          report(event.text || "Agent request failed.");
          queueRefresh(event.sessionId, true, true);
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
  }, [native, refreshList, refreshModels, refreshSession, report, onNotify]);
  useEffect(() => {
    if (!remote) return;
    const sync = () => {
      void refreshList().catch(report);
      void refreshModels().catch(report);
      if (selectedRef.current) void refreshSession(selectedRef.current, true).catch(report);
    };
    window.addEventListener("h-studio-chat-resync", sync);
    return () => window.removeEventListener("h-studio-chat-resync", sync);
  }, [remote, refreshList, refreshModels, refreshSession, report]);
  const restoredScroll = useRef<string | null>(null);
  useLayoutEffect(() => {
    const scroller = transcript.current;
    if (!scroller || !session?.id || restoredScroll.current === session.id) return;
    restoredScroll.current = session.id;
    const position = SESSION_SCROLL.get(session.id);
    autoScroll.current = position?.atBottom ?? true;
    scroller.scrollTop = autoScroll.current ? scroller.scrollHeight : position?.top || 0;
    setShowScrollToBottom(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 160);
  }, [session?.id]);
  useEffect(() => {
    const scroller = transcript.current;
    if (!scroller) return;
    // Keep the newest message in view as the window/sidebar changes width.
    // A reader who has scrolled up retains control of the transcript.
    const observer = new ResizeObserver(() => {
      if (autoScroll.current) scroller.scrollTop = scroller.scrollHeight;
      setShowScrollToBottom(scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 160);
    });
    observer.observe(scroller);
    if (scroller.firstElementChild)
      observer.observe(scroller.firstElementChild);
    return () => observer.disconnect();
  }, [session?.id]);
  useEffect(() => {
    if (session?.id && !remote) messageInput.current?.focus({preventScroll: true});
  }, [session?.id, remote]);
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
      void copyText(value).then(() => onNotify("Copied")).catch((error) => onNotify(errorText(error), true));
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
  const create = () => {
    if (busy || !draftTemplate.current) return;
    draftMode.current = preferDraft = true;
    if (draftSession.current) drafts.current.set(draftSession.current, textRef.current);
    drafts.current.delete(NEW_CHAT_KEY);
    saveAttachments(NEW_CHAT_KEY, []);
    draftSession.current = NEW_CHAT_KEY;
    setPendingChat({
      ...draftTemplate.current,
      profileAlias: imageProfile ? IMAGE_PROFILE_PREFIX + imageProfile.apiAlias : profile?.apiAlias || profiles[0]?.apiAlias || "",
      externalModelId: session?.externalModelId || (!profiles.length ? externalModels[0]?.id || null : null),
    });
    setSelected(null);
    initialSessionPublished.current = true;
    onNavigateSession?.(null);
    setSession(null);
    setText("");
    textRef.current = "";
    setSendError(null);
    setToolsOpen(false);
    if (!remote) requestAnimationFrame(() => messageInput.current?.focus({preventScroll: true}));
  };
  useImperativeHandle(remoteControlsRef, () => ({newChat: create}));
  const handledChatRequest = useRef<number | null>(null);
  useEffect(() => {
    if (!newChatRequest || handledChatRequest.current === newChatRequest.id || remote || !native || !loaded || busy || !draftTemplate.current) return;
    handledChatRequest.current = newChatRequest.id;
    create();
    drafts.current.set(NEW_CHAT_KEY, newChatRequest.text);
    textRef.current = newChatRequest.text;
    setText(newChatRequest.text);
    onNewChatRequestHandled?.(newChatRequest.id);
    requestAnimationFrame(() => {
      messageInput.current?.focus({preventScroll: true});
      messageInput.current?.setSelectionRange(newChatRequest.text.length, newChatRequest.text.length);
    });
  }, [newChatRequest, remote, native, loaded, busy, pendingChat, onNewChatRequestHandled]);
  const remoteTitle = selected ? session?.title || "Opening chat…" : "New chat";
  const remoteProject = session?.projectDirectory ? sessionLabel(session) : "";
  const canCreateRemote = native && !busy && loaded && !!draftTemplate.current;
  useEffect(() => {
    onRemoteViewChange?.({title: remoteTitle, project: remoteProject, canCreate: canCreateRemote});
  }, [remoteTitle, remoteProject, canCreateRemote, onRemoteViewChange]);
  const configure = (
    patch: Partial<AgentConfig>,
    alias = session?.profileAlias,
    projectDirectory?: string,
    externalModelId: string | null = session?.externalModelId || null
  ) => {
    if (!session || isWorking) return Promise.resolve(false);
    const id = session.id;
    const levels = externalModelId
      ? externalModels.find((item) => item.id === externalModelId)
          ?.reasoningEffortLevels
      : library.find(
          (item) =>
            item.path ===
            profiles.find((profile) => profile.apiAlias === alias)?.modelPath
        )?.capabilities?.reasoningEffortLevels;
    return operation(async () => {
      const config = {
        ...session.config,
        ...patch,
        reasoningEffort: supportedReasoningEffort(levels,
          patch.reasoningEffort === undefined ? session.config.reasoningEffort : patch.reasoningEffort),
      };
      if (!selected) {
        setPendingChat({...session, profileAlias: alias || "", externalModelId,
          config, projectDirectory: projectDirectory ?? session.projectDirectory});
        return;
      }
      const saved = await api.agentConfigure(
        id,
        alias || "",
        config,
        projectDirectory,
        externalModelId
      );
      verifyPermissionChange(saved, patch.permissionMode);
      if ((saved.externalModelId || null) !== externalModelId)
        throw Error(
          "The desktop process did not apply the model selection. Rebuild and restart hStudio."
        );
      if (
        patch.systemPrompt !== undefined &&
        (saved.config.systemPrompt ?? "") !== patch.systemPrompt
      ) {
        throw new Error(
          "The desktop process did not save the system prompt. Rebuild and restart hStudio."
        );
      }
      if (selectedRef.current === id) setSession(saved);
      await refreshSession(id);
    });
  };
  const applyProject = () => {
    if (!session || isWorking) return;
    void configure({}, session.profileAlias, project).then(saved => {
      if (saved) setProjectOpen(false);
    });
  };
  const send = () => {
    if (!session || !loaded || !hasMessage || isWorking || busy || !canInfer) return;
    const submitted = text;
    autoScroll.current = true;
    setSendError(null);
    void operation(async () => {
      let target = session;
      try {
        const uploads = await Promise.all(attachments.map(attachmentUpload));
        if (!selected) {
          target = await api.agentCreate(session.projectDirectory, session.profileAlias, session.externalModelId || null);
          drafts.current.set(target.id, submitted);
          if (attachments.length) {
            saveAttachments(target.id, attachments);
            saveAttachments(NEW_CHAT_KEY, []);
          }
          draftMode.current = preferDraft = false;
          selectedRef.current = target.id;
          setSelected(target.id);
          initialSessionPublished.current = true;
          onNavigateSession?.(target.id);
          setSession(target);
          setSessions(current => [target, ...current.filter(item => item.id !== target.id)]);
          target = await api.agentConfigure(target.id, session.profileAlias, session.config,
            session.projectDirectory, session.externalModelId || null);
          if (selectedRef.current === target.id) setSession(target);
        }
        await api.agentSend(target.id, submitted, uploads.length ? uploads : undefined);
        saveAttachments(target.id, []);
        if (!selected && draftTemplate.current) setPendingChat(draftTemplate.current);
        drafts.current.set(target.id, "");
        drafts.current.delete(NEW_CHAT_KEY);
        if (selectedRef.current === target.id) {
          textRef.current = "";
          setText("");
          setApproval(null);
          setWorkingLabel("Working");
        }
        await refreshSession(target.id, false);
        await refreshList();
      } catch (error) {
        if (selectedRef.current === target.id || !selectedRef.current) setSendError(errorText(error));
        throw error;
      }
    });
  };
  const groupedSessions = groupChatSessions(sessions);
  const chatButton = (item: AgentSession) => (
    <button
      key={item.id}
      className={`agent-session-item ${
        selected === item.id ? "selected" : ""
      }`}
      onClick={() => { draftMode.current = preferDraft = false; setSelected(item.id); initialSessionPublished.current = true; onNavigateSession?.(item.id); }}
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
      aria-current={selected === item.id ? "page" : undefined}
    >
      <span className="agent-session-title"><span>{item.title}</span>
        <ActivityIndicator state={agentIsWorking(item.status) ? "working" : chatIndicators[item.id]} />
      </span>
    </button>
  );

  if (storageIssue) return <div className="agent-unavailable" role="status">
    <div><BrandMark/><h2>{storageIssue.title}</h2><p>{storageIssue.message}</p>
      {storageIssue.guideUrl && <a href={storageIssue.guideUrl} target="_blank" rel="noopener noreferrer">Read the access guide</a>}
    </div>
  </div>;
  return (
    <div className="agent-page">
      {
        <div className={`agent-workspace ${sidebarOpen ? "with-sidebar" : ""}`}>
            <aside
              className={`agent-sessions workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
              aria-hidden={!sidebarOpen}
              inert={!sidebarOpen}
              id="agent-session-sidebar"
              aria-label="hChat"
            >
              <h2>hChat</h2>
              <Button
                icon="compose"
                disabled={!native || busy || !loaded || !draftTemplate.current}
                disabledReason={
                  !native
                    ? "Open the desktop app to chat."
                    : "Wait for the current action."
                }
                onClick={create}
              >
                New chat
              </Button>
              {!loaded ? (
                <p className="workspace-empty">Loading chats…</p>
              ) : <nav aria-label="hChat conversations">
                {groupedSessions.projects.length > 0 && <>
                  <h3>Projects</h3>
                  {groupedSessions.projects.map(project => <Disclosure key={project.path} className="agent-project-group"
                    summary={<><Icon name="folder"/><span title={project.path}>{project.name}</span></>}
                    open={expandedProjects[project.path] ?? project.path === selectedProject}
                    onOpenChange={expanded => {
                      PROJECT_EXPANSION.set(project.path, expanded);
                      setExpandedProjects(current => ({...current, [project.path]: expanded}));
                    }}>
                    <div className="agent-project-chats">{project.chats.map(chatButton)}</div>
                  </Disclosure>)}
                </>}
                {(groupedSessions.recent.length > 0 || !groupedSessions.projects.length) && <>
                  <h3>Recent chats</h3>
                  {groupedSessions.recent.map(chatButton)}
                  {!groupedSessions.recent.length && <p className="workspace-empty">Your conversations will appear here.</p>}
                </>}
              </nav>}
            </aside>
          <section className="agent-main" aria-label="hChat conversation">
            {!session ? (
              selected ? (
                <Empty icon="message" title="Opening chat…" />
              ) : (
                <ChatWelcome />
              )
            ) : (
              <>
                <div className="agent-content">
                  <div className="agent-chat-column">
                    <div
                      className="agent-transcript"
                      ref={transcript}
                      onScroll={(event) => {
                        const node = event.currentTarget;
                        const distance = node.scrollHeight - node.scrollTop - node.clientHeight;
                        autoScroll.current = distance < 100;
                        if (session?.id) SESSION_SCROLL.set(session.id, {top: node.scrollTop, atBottom: autoScroll.current});
                        setShowScrollToBottom(distance > 160);
                      }}
                      aria-label="Conversation history"
                      role="log"
                      aria-live="off"
                    >
                      <div
                        className={`agent-transcript-content${
                          !session.messages.length && !sendError && !session.sendError && !session.lastError ? " is-empty" : ""
                        }`}
                      >
                        {!session.messages.length && !sendError && !session.sendError && !session.lastError && <ChatWelcome />}
                        <ChatTranscript
                          session={session}
                          workingLabel={workingLabel}
                          activeWork={activeWork}
                          failure={sendError}
                          onCopy={copyMessage}
                        >
                          <Presence show={!!approval}>
                          {approval && (
                            <section
                              className="agent-approval"
                              aria-label="Tool approval required"
                            >
                              <div className="agent-approval-heading">
                                <ToolIcon call={{id: approval.id, name: approval.toolName, arguments: JSON.stringify(approval.arguments), presentation: approval.presentation}} snapshots={session.toolIcons}/>
                                <strong>{toolEventLabel(JSON.stringify({name: approval.toolName, arguments: approval.arguments, presentation: approval.presentation}))}</strong>
                                <Badge tone="warning">Approval required</Badge>
                              </div>
                              {approval.explanation && (
                                <p>{approval.explanation}</p>
                              )}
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
                                      setWorkingLabel("Working");
                                      await refreshSession(session.id, false);
                                    })
                                  }
                                >
                                  Deny
                                </Button>
                                <Button
                                  variant="primary"
                                  disabled={busy || remote && !!approval.desktopOnly}
                                  disabledReason={remote && approval.desktopOnly ? `Approve this installation in hStudio on ${remoteDeviceName || deviceName || "the host computer"}.` : undefined}
                                  onClick={() =>
                                    void operation(async () => {
                                      await api.agentApprove(
                                        session.id,
                                        approval.id,
                                        true
                                      );
                                      setApproval(null);
                                      setWorkingLabel("Working");
                                      await refreshSession(session.id, false);
                                    })
                                  }
                                >
                                  Allow once
                                </Button>
                              </div>
                            </section>
                          )}
                          </Presence>
                        </ChatTranscript>
                      </div>
                    </div>
                    <div className="agent-composer-wrap">
                      <button className={`agent-scroll-bottom${showScrollToBottom ? " is-visible" : ""}`}
                        aria-label="Scroll to latest message" aria-hidden={!showScrollToBottom}
                        tabIndex={showScrollToBottom ? 0 : -1} disabled={!showScrollToBottom}
                        onClick={() => transcript.current?.scrollTo({
                          top: transcript.current.scrollHeight,
                          behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth",
                        })}>
                        <Icon name="arrowDown" />
                      </button>
                      <div className="agent-composer"
                        onDragOver={event => { if (event.dataTransfer.types.includes("Files")) event.preventDefault(); }}
                        onDrop={event => {
                          if (!event.dataTransfer.files.length) return;
                          event.preventDefault();
                          if (native && !busy && !isWorking) addAttachments(Array.from(event.dataTransfer.files));
                        }}>
                        <div className="agent-composer-model-row">
                          {!remote ? <Button
                            small
                            icon="folder"
                            title={session.projectDirectory || "Choose a project folder."}
                            disabled={busy || isWorking || !native}
                            disabledReason={isWorking ? "Stop this turn before changing project." : !native ? "Open the desktop app to choose a project." : "Wait for the current action."}
                            onClick={() => {
                              setProject(session.projectDirectory);
                              setProjectOpen(true);
                            }}
                          >
                            <span className="agent-project-label">
                              {session.projectDirectory ? sessionLabel(session) : "Add project"}
                            </span>
                          </Button> : session.projectDirectory ? <Tooltip content={session.projectDirectory} focusable>
                            <span className="agent-project-readonly"><Icon name="folder"/><span className="agent-project-label">{sessionLabel(session)}</span></span>
                          </Tooltip> : null}
                          {!usesImageModel && <Button
                            small
                            icon="tools"
                            ariaLabel="Tools"
                            title="Tools, skills and token estimates"
                            onClick={() => setToolsOpen(true)}
                          >
                            <span className="agent-tools-label">Tools</span>
                            <span className="agent-enabled-count">
                              {estimate?.tools.length || ""}
                            </span>
                          </Button>}
                          {(showStartProvider || onChatRemotely) && (
                            <div className="agent-composer-runner">
                            {onChatRemotely && <Button small icon="chatSharing" onClick={onChatRemotely}>Chat sharing</Button>}
                            {showStartProvider &&
                              <RunnerControls
                                runner={
                                  runner ||
                                  ({
                                    state: "stopped",
                                    active: false,
                                  } as import("./lib/types").AppSnapshot["runner"])
                                }
                                service={runnerService}
                                models={runnerModels}
                                remoteDeviceName={remoteDeviceName}
                                native={native}
                                busy={runnerBusy}
                                operation={runnerOperation}
                                onRefresh={onRefreshRunner}
                                settings={remote ? undefined : settings} library={library} onNotify={onNotify}
                              />}
                            </div>
                          )}
                        </div>
                        {attachments.length > 0 && <div className="agent-attachment-draft">
                          {attachments.map((file, index) => <div className="agent-attachment-chip" key={`${index}:${file.name}`}>
                            <Icon name={isPhoto(file) ? "image" : "file"} />
                            <span title={file.name}>{file.name}</span>
                            <Button small icon="close" ariaLabel={`Remove ${file.name}`} disabled={busy || isWorking}
                              onClick={() => saveAttachments(attachmentKey, attachments.filter((_, i) => i !== index))} />
                          </div>)}
                        </div>}
                        <textarea
                          ref={messageInput}
                          onPaste={event => {
                            if (!native || !event.clipboardData.files.length || busy || isWorking) return;
                            event.preventDefault();
                            addAttachments(Array.from(event.clipboardData.files));
                          }}
                          aria-label="Message the agent"
                          placeholder={
                            usesImageModel ? "Describe an image…" : session.projectDirectory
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
                              multiple
                              onChange={(event) => {
                                const files = Array.from(event.target.files || []);
                                if (files.length) addAttachments(files);
                                event.target.value = "";
                              }}
                            />
                            <Button
                              small
                              icon="plus"
                              ariaLabel="Attach files"
                              title="Attach files"
                              disabled={busy || isWorking || !native || (usesImageModel && !imageModel?.supportsEdit)}
                              onClick={() => fileInput.current?.click()}
                            />
                            <ChatModelPicker
                              internalLabel={remoteDeviceName || deviceName || "This device"}
                              options={[
                                ...profiles.map((item) => {
                                  const data = library.find(
                                    (model) => model.path === item.modelPath
                                  );
                                  return {
                                    alias: item.apiAlias,
                                    label: profileLabel(item),
                                    source: "internal" as const,
                                    provider: "llama.cpp",
                                    contextSize: item.apiAlias === profile?.apiAlias ? context
                                      : residentContext(item.apiAlias) ?? resolveModelContext(item, settings.contextSize, data),
                                    autoContext: isAutoContext(item, settings.contextSize),
                                    capabilities: ["Text", ...(localImageInput(item.projectorPath) ? ["Image input"] : []),
                                      ...(data?.capabilities?.toolCalls === true ? ["Tools"] : [])],
                                    editDisabledReason: onEditInternalModel ? internalProfileEditBlockedReason
                                      : "Edit API profiles in the desktop app.",
                                    efforts:
                                      data?.capabilities
                                        ?.reasoningEffortLevels || [],
                                    defaultEffort:
                                      item.reasoningEffort ||
                                      data?.capabilities
                                        ?.reasoningEffortDefault,
                                  };
                                }),
                                ...imageOptions.map(({profile: item, model}) => ({
                                  alias: IMAGE_PROFILE_PREFIX + item.apiAlias,
                                  label: profileLabel(item),
                                  source: "internal" as const,
                                  provider: "stable-diffusion.cpp",
                                  imageModel: true,
                                  defaultImageSize: model.width && model.height ? {width: model.width, height: model.height} : undefined,
                                  editDisabledReason: onEditInternalModel ? internalProfileEditBlockedReason
                                    : "Edit API profiles in the desktop app.",
                                  capabilities: ["Image generation", ...(model.supportsEdit ? ["Image editing"] : [])],
                                  efforts: [],
                                })),
                                ...externalModels.map((item) => ({
                                  alias: `external:${item.id}`,
                                  label: item.displayName,
                                  source: "external" as const,
                                  provider: item.providerName,
                                  contextSize: item.id === externalModel?.id ? context : item.contextTokens,
                                  capabilities: ["Text", ...(item.metadata?.capabilities?.imageInput === true ? ["Image input"] : []),
                                    ...(item.metadata?.capabilities?.imageOutput === true ? ["Image output"] : []),
                                    ...(item.metadata?.capabilities?.toolCalls === true ? ["Tools"] : [])],
                                  efforts: item.reasoningEffortLevels || [],
                                  defaultEffort: item.metadata?.capabilities?.reasoningEffortDefault,
                                })),
                              ]}
                              value={
                                session.externalModelId
                                  ? `external:${session.externalModelId}`
                                  : imageProfile ? IMAGE_PROFILE_PREFIX + imageProfile.apiAlias : session.profileAlias
                              }
                              effort={session.config.reasoningEffort}
                              imageSize={usesImageModel ? session.config.imageSize : null}
                              disabled={busy || isWorking}
                              onAddModel={() => {
                                setEditingModel(null);
                                setModelDialogOpen(true);
                              }}
                              onSelect={(alias, effort, imageSize) => {
                                const external = externalModels.find(
                                  (item) => `external:${item.id}` === alias
                                );
                                void configure(
                                  { reasoningEffort: effort, imageSize: imageSize ?? null },
                                  external ? session.profileAlias : alias,
                                  undefined,
                                  external?.id || null
                                );
                              }}
                              onEditModel={(alias) => {
                                if (alias.startsWith(IMAGE_PROFILE_PREFIX) || profiles.some(item => item.apiAlias === alias)) {
                                  onEditInternalModel?.(alias);
                                  return;
                                }
                                const model = externalModels.find(item => `external:${item.id}` === alias);
                                if (model) { setEditingModel(model); setModelDialogOpen(true); }
                              }}
                              onDownloadModel={onDiscover}
                            />
                            {!usesImageModel && <span className="agent-permission-select">
                              <Select
                                aria-label="Tool permissions"
                                className="chat-permission-trigger"
                                menuClassName="chat-permission-menu"
                                fitContent
                                optionIcons={{ask: "hand", fullAccess: "alert"}}
                                optionClassNames={{fullAccess: "is-full-access"}}
                                optionDescriptions={{
                                  ask: "Always ask to edit external files and use the internet",
                                  fullAccess:
                                    "Unrestricted access to the internet and any file on your computer",
                                }}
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
                            </span>}
                          </div>
                          {!usesImageModel && <ContextUsage
                            context={context}
                            autoContext={autoContext}
                            usage={session.usage}
                            estimatedTokens={estimate?.requestTokens}
                          />}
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
                                busy || !loaded || !hasMessage || !native || !canInfer
                              }
                              disabledReason={
                                !usesExternal && !inferenceReady
                                  ? runnerBusy || runnerOperation === "starting" || runner?.state === "starting"
                                    ? "Wait for the provider to finish starting."
                                    : "Start the provider or select an external model"
                                  : usesImageModel ? imageSendBlock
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
                      footer={selected ?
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
                        </Button> : undefined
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
                            ? "Full access: enabled tools run without approval. New integration setup still requires confirmation."
                            : "Reads, project edits and sandboxed commands run directly. Other changes, unrestricted commands, internet requests and integration calls ask for approval."}
                        </p>
                        <Field
                          label="System prompt"
                          help={
                            isWorking
                              ? "Stop this turn before changing the system prompt."
                              : "Applies from the next message in this chat."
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
                              {(feature.key === "skills" || feature.key === "integrations") && <Tooltip content={remote ? `Manage ${feature.key === "skills" ? "skills" : "plugins"} on ${remoteDeviceName || deviceName || "the host computer"}.` : ""}>
                                <button className="agent-feature-manage" disabled={remote || !onManageIntegrations} onClick={() => {
                                  setToolsOpen(false);
                                  onManageIntegrations?.(feature.key === "skills" ? "skills" : "plugins");
                                }}>Manage {feature.key === "skills" ? "skills" : "plugins"}</button>
                              </Tooltip>}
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
          initialEffort={session?.externalModelId === editingModel?.id ? session?.config.reasoningEffort : null}
          onRemove={async (id) => {
            await api.agentDeleteExternalModel(id);
            await refreshModels();
            if (session?.externalModelId === id)
              await configure({reasoningEffort: null}, session.profileAlias || profiles[0]?.apiAlias || "", undefined, null);
          }}
          onClose={() => {
            setModelDialogOpen(false);
            setEditingModel(null);
          }}
          onSave={async (input: AgentExternalModelInput, effort?: string | null) => {
            const saved = await api.agentSaveExternalModel(input);
            await refreshModels();
            if (session && !isWorking && (!editingModel || session.externalModelId === saved.id)) {
              const selected = await configure(
                { reasoningEffort: supportedReasoningEffort(saved.reasoningEffortLevels, effort === undefined && session.externalModelId === saved.id ? session.config.reasoningEffort : effort) },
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
      {!remote && projectOpen && session && (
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
                onChange={(event) => setProject(event.target.value)}
              />
              {!remote && <Button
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
              </Button>}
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
                    saveAttachments(id, []);
                    if (draftSession.current === id) {
                      draftSession.current = null;
                      textRef.current = "";
                      setText("");
                    }
                    if (selectedRef.current === id) {
                      draftMode.current = preferDraft = true;
                      selectedRef.current = null;
                      onNavigateSession?.(null);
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
  if (approval.toolName === "attach_file" && typeof args.fileName === "string") {
    return <div className="agent-change-preview">
      <strong>{args.fileName}{typeof args.sizeBytes === "number" ? ` · ${bytes(args.sizeBytes)}` : ""}</strong>
      {typeof args.resolvedPath === "string" && <pre>{args.resolvedPath}</pre>}
    </div>;
  }
  if (typeof args.integrationId === "string") {
    const integration=args.integration && typeof args.integration === "object" ? args.integration as Record<string,unknown> : {};
    return <div className="agent-change-preview">
      <strong>{typeof args.toolName === "string" ? args.toolName : "Integration setup"}</strong>
      <span>{typeof integration.name === "string" ? integration.name : args.integrationId}</span>
      {typeof integration.endpoint === "string" ? <span>{integration.endpoint}</span> : null}
      {args.arguments && typeof args.arguments === "object" ? <pre>{JSON.stringify(args.arguments, null, 2)}</pre> : null}
    </div>;
  }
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

function ChatWelcome() {
  return (
    <div className="agent-welcome">
      <BrandMark />
      <p>Send a message to start a conversation</p>
    </div>
  );
}
