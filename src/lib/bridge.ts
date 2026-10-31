import type { AgentSession, AgentConfig, AgentApproval, AgentEstimate, AgentSkill, AgentExternalModel, AgentExternalModelInput, AgentEvent } from "./agent";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { remoteChatCall, isRemoteChat } from "./remoteChatTransport";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  HubSearchPage,
  HubFile,
  ModelMemoryMetadata,
  DownloadJob,
  RemoteAccessStatus,
  LanAccessStatus,
  RemoteHealthCheck,
  SystemServiceStatus,
  RemoteChatStatus,
  RemoteChatPairing,
  NetworkApiKey, IssuedApiKey, ConnectionSetupStatus,
} from "./types";
export const isNative = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
async function call<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (isRemoteChat()) return remoteChatCall<T>(command, args);
  if (!isNative()) throw new Error("This operation requires the desktop app.");
  return invoke<T>(command, args);
}
export async function listenAgentEvents(handler: (event: AgentEvent) => void): Promise<() => void> {
  if (!isRemoteChat()) return listen<AgentEvent>("agent-event", ({payload}) => handler(payload));
  const stream = new EventSource("/chat/events", {withCredentials: true});
  const receive = (event: MessageEvent) => {
    try { handler(JSON.parse(event.data) as AgentEvent); } catch { /* A reconnect fetches durable session state. */ }
  };
  stream.addEventListener("agent-event", receive as EventListener);
  stream.addEventListener("resync", () => window.dispatchEvent(new Event("llama-deck-chat-resync")));
  stream.onopen = () => window.dispatchEvent(new Event("llama-deck-chat-resync"));
  stream.onerror = () => window.dispatchEvent(new Event("llama-deck-chat-stream-error"));
  return () => stream.close();
}
export const api = {
  chatRemoteStatus: () => call<RemoteChatStatus>("chat_remote_status"),
  setChatRemoteEnabled: (enabled: boolean) => call<RemoteChatStatus>("set_chat_remote_enabled", {enabled}),
  chatRemotePairing: (transport: "lan" | "tailscale" = "lan") => call<RemoteChatPairing>("chat_remote_pairing", {transport}),
  setChatTailscaleEnabled: (enabled: boolean) => call<RemoteChatStatus>("set_chat_tailscale_enabled", {enabled}),
  connectionSetupStatus: () => call<ConnectionSetupStatus>("connection_setup_status"),
  enableSshServer: () => call<ConnectionSetupStatus>("enable_ssh_server"),
  tailscaleSetupStatus: () => call<ConnectionSetupStatus>("tailscale_setup_status"),
  setupTailscale: () => call<ConnectionSetupStatus>("setup_tailscale"),
  tailscaleConnect: () => call<ConnectionSetupStatus>("tailscale_connect"),
  installTailscale: () => call<ConnectionSetupStatus>("install_tailscale"),
  openTailscaleDownload: () => call<void>("open_tailscale_download"),
  publicIp: () => call<string>("public_ip"),
  listApiKeys: (scope: "lan" | "https") => call<NetworkApiKey[]>("list_api_keys", {scope}),
  issueApiKey: (scope: "lan" | "https", name: string, id: string | null = null) => call<IssuedApiKey>("issue_api_key", {scope,name,id}),
  revokeApiKey: (scope: "lan" | "https", id: string) => call<void>("revoke_api_key", {scope,id}),
  chatRemoteRevoke: (deviceId: string) => call<RemoteChatStatus>("chat_remote_revoke", {deviceId}),
  dismissRunnerError: (expected: string) => call<void>("dismiss_runner_error", {expected}),
  setPowerAccess: (enabled: boolean) => call<void>("set_power_access", {enabled}),
  agentSessions: () => call<AgentSession[]>("agent_sessions"),
  agentSession: (id: string) => call<AgentSession>("agent_session", {id}),
  agentDraft: () => call<AgentSession>("agent_draft"),
  agentCreate: (projectDirectory: string, profileAlias: string, externalModelId: string | null = null) => call<AgentSession>("agent_create", {projectDirectory, profileAlias, externalModelId}),
  agentConfigure: (id: string, profileAlias: string, config: AgentConfig, projectDirectory?: string, externalModelId: string | null = null) => call<AgentSession>("agent_configure", {id, profileAlias, config, projectDirectory, externalModelId}),
  agentRename: (id: string, title: string) => call<AgentSession>("agent_rename", {id, title}),
  agentExternalModels: () => call<AgentExternalModel[]>("agent_external_models"),
  agentSaveExternalModel: (model: AgentExternalModelInput) => call<AgentExternalModel>("agent_save_external_model", {model}),
  agentDeleteExternalModel: (id: string) => call<void>("agent_delete_external_model", {id}),
  getConnectionIdentity: () => call<{username: string | null}>("get_connection_identity"),
  agentDelete: (id: string) => call<void>("agent_delete", {id}),
  agentEstimate: (id: string | null, draft?: AgentSession) => call<AgentEstimate>("agent_estimate", {id, draft}),
  agentSkills: (id: string | null, draft?: AgentSession) => call<AgentSkill[]>("agent_skills", {id, draft}),
  agentPendingApproval: (id: string) => call<AgentApproval | null>("agent_pending_approval", {id}),
  agentSend: (id: string, text: string) => call<string>("agent_send", {id, text}),
  agentCancel: (id: string) => call<void>("agent_cancel", {id}),
  agentApprove: (id: string, approvalId: string, allow: boolean) => call<void>("agent_approve", {id, approvalId, allow}),
  chooseAgentDirectory: () => call<string | null>("choose_agent_directory"),
  exportRemoteCa: () => call<string | null>("export_remote_ca"),
  getSnapshot: () => call<AppSnapshot>("get_snapshot"),
  getSettings: () => call<Settings>("get_settings"),
  saveSettings: (settings: Settings) =>
    call<Settings>("save_settings", { settings }),
  chooseDirectories: () => call<string[]>("choose_directories"),
  chooseGgufFile: () => call<string | null>("choose_gguf_file"),
  scanModels: () => call<ScannedModel[]>("scan_models"),
  deleteModel: (model: ScannedModel) =>
    call<{ settings: Settings; models: ScannedModel[]; warnings: string[] }>(
      "delete_model",
      {
        id: model.id,
        expectedSizeBytes: model.sizeBytes,
        expectedModifiedAt: model.modifiedAt,
      },
    ),
  startRunner: () => call<void>("start_runner"),
  stopRunner: () => call<void>("stop_runner"),
  searchModels: (query: string, cursor: string | null = null) =>
    call<HubSearchPage>("search_models", { query, cursor }),
  listRepositoryFiles: (repo: string) =>
    call<HubFile[]>("list_repository_files", { repo }),
  inspectRepositoryFile: (repo: string, file: string, revision: string) =>
    call<ModelMemoryMetadata>("inspect_repository_file", {
      repo,
      file,
      revision,
    }),
  startDownload: (repo: string, file: string, revision: string) =>
    call<DownloadJob>("start_download", { repo, file, revision }),
  resumeDownload: (id: string) => call<DownloadJob>("resume_download", { id }),
  cancelDownload: (id: string) => call<void>("cancel_download", { id }),
  getRemoteAccess: () => call<RemoteAccessStatus>("get_remote_access"),
  getLanAccess: () => call<LanAccessStatus>("get_lan_access"),
  checkRemoteAccess: (transport: "https" | "lan") =>
    call<RemoteHealthCheck>("check_remote_access", { transport }),
  getSystemServiceStatus: () =>
    call<SystemServiceStatus>("system_service_status"),
  uninstallRunnerService: () =>
    call<SystemServiceStatus>("uninstall_runner_service"),
  installSystemService: (enabled: boolean) =>
    call<SystemServiceStatus>("install_system_service", { enabled }),
};
export const DEFAULT_SETTINGS: Settings = {
  apiPort: 8082,
  runnerPath: "",
  modelDirectories: [],
  downloadDirectory: "",
  runnerAutostart: false,
  appAutostart: false,
  startMinimized: false,
  closeToTray: false,
  contextSize: 32768,
  modelIdleTimeoutSeconds: 60,
  memoryReserveMib: 0,
  runnerMemoryLimitMib: 0,
  vramReserveMib: 0,
  runnerVramLimitMib: 0,
  gpuLayers: "all",
  device: "",
  amdVulkanWorkaround: false,
  exposedModelPaths: [],
  modelProfiles: [],
  remoteAccess: {
    enabled: false,
    bindAddress: "0.0.0.0",
    port: 8443,
    advertisedHost: "",
    certificatePath: "",
    privateKeyPath: "",
  },
  lanAccess: {
    enabled: false,
    bindAddress: "0.0.0.0",
    port: 8083,
    advertisedHost: "",
  },
  remoteChat: {enabled: false, port: 8084},
  runnerBeforeLogin: false,
};
