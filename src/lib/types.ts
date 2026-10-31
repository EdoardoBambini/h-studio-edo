export interface DraftProfile {
  modelPath: string;
  specType: "draft-dflash" | "draft-simple";
  draftMax: number;
  gpuLayers: string | null;
  device: string | null;
  sampling: "greedy" | "probabilistic";
}
export interface ModelProfile {
  flashAttention: "auto" | "on" | "off" | null;
  fit: "on" | "off" | null;
  id: string;
  apiAlias: string;
  name: string;
  modelPath: string;
  enabled: boolean;
  contextSize: number | null;
  reasoning: "auto" | "on" | "off";
  reasoningBudget: number | null;
  reasoningEffort: string | null;
  temperature: number | null;
  topP: number | null;
  topK: number | null;
  minP: number | null;
  repeatPenalty: number | null;
  gpuLayers: string | null;
  device: string | null;
  draft: DraftProfile | null;
}
export interface RemoteAccessSettings {
  enabled: boolean;
  bindAddress: string;
  port: number;
  advertisedHost: string;
  certificatePath: string;
  privateKeyPath: string;
}
export interface LanAccessSettings {
  enabled: boolean;
  bindAddress: string;
  port: number;
  advertisedHost: string;
}
export interface RemoteChatSettings {
  enabled: boolean;
  tailscaleEnabled?: boolean;
  port: number;
}
export interface RemoteChatDevice {
  transport: "lan" | "tailscale";
  id: string;
  label: string;
  pairedAt: string;
  lastSeenAt: string;
}
export interface RemoteChatStatus {
  enabled: boolean;
  tailscaleEnabled: boolean;
  running: boolean;
  port: number;
  urls: string[];
  error: string | null;
  devices: RemoteChatDevice[];
}
export interface RemoteChatPairing {
  code: string;
  url: string;
  qrSvg: string;
  expiresAt: string;
}
export interface RemoteChatBootstrap {
  settings: Settings;
  snapshot: AppSnapshot;
  externalModels: import("./agent").AgentExternalModel[];
  hostName: string;
}
export interface Settings {
  apiPort: number;
  runnerPath: string;
  modelDirectories: string[];
  downloadDirectory: string;
  runnerAutostart: boolean;
  appAutostart: boolean;
  startMinimized: boolean;
  closeToTray: boolean;
  contextSize: number;
  modelIdleTimeoutSeconds: number;
  memoryReserveMib: number;
  runnerMemoryLimitMib: number;
  vramReserveMib: number;
  runnerVramLimitMib: number;
  gpuLayers: string;
  device: string;
  amdVulkanWorkaround: boolean;
  exposedModelPaths: string[];
  modelProfiles: ModelProfile[];
  remoteAccess: RemoteAccessSettings;
  lanAccess: LanAccessSettings;
  sshAccess: {enabled: boolean; port: number};
  remoteChat: RemoteChatSettings;
  runnerBeforeLogin: boolean;
  bootDesktopStartup?: Pick<Settings, "appAutostart" | "startMinimized" | "runnerAutostart" | "closeToTray"> | null;
}
export interface RemoteAccessStatus {
  running: boolean;
  error: string | null;
  url: string | null;
  certificateFingerprint: string | null;
  caCertificate: string | null;
  configured: boolean;
  /** Names/IPs verified against the identity currently served, not a file preview. */
  coveredAddresses?: string[];
  bindAddress?: string | null;
  port?: number | null;
}
export interface LanAccessStatus {
  running: boolean;
  error: string | null;
  url: string | null;
  configured: boolean;
  addresses: string[];
  preferredAddress?: string | null;
}
export type LanStatus = LanAccessStatus;
export interface RemoteHealthCheck {
  checkedAt: string;
  transport: "https" | "lan";
  listenerReady: boolean;
  tlsTrusted: boolean | null;
  authenticationValid: boolean;
  upstreamReady: boolean;
  advertisedHostMatches: boolean | null;
  externalReachability: "not-tested";
  error: string | null;
}
export interface ModelDefaults {
  temperature: number | null;
  topP: number | null;
  topK: number | null;
  minP: number | null;
  repeatPenalty: number | null;
  source: "gguf" | "unavailable";
}
export interface ModelCapabilities {
  reasoning: boolean | null;
  thinkingToggle: boolean | null;
  reasoningEffort: boolean | null;
  reasoningEffortLevels?: string[] | null;
  reasoningEffortDefault?: string | null;
  toolCalls?: boolean | null;
  source: "gguf-chat-template" | "unavailable";
}
export interface ModelMemoryMetadata {
  architecture: string | null;
  blockCount: number | null;
  embeddingLength: number | null;
  attentionHeadCount: number | null;
  attentionHeadCountKv: number | null;
  attentionKeyLength: number | null;
  attentionValueLength: number | null;
  contextLength: number | null;
  tensorDataBytes: number | null;
  slidingWindow: number | null;
  recurrentLayers?: boolean[] | null;
  fullAttentionInterval?: number | null;
  nextnPredictLayers?: number | null;
  ssmConvKernel?: number | null;
  ssmInnerSize?: number | null;
  ssmStateSize?: number | null;
  ssmGroupCount?: number | null;
  hasRecurrentState: boolean;
  hasPerLayerAttention: boolean;
}
export interface SystemServiceStatus {
  supported: boolean;
  setupRequired: boolean;
  installed: boolean;
  controlReady: boolean;
  enabled: boolean;
  active: boolean;
  mode: "desktop" | "service";
  reason: string | null;
  warning?: string | null;
}
export interface RunnerModel {
  id: string;
  name: string;
  path: string | null;
  state: string;
  contextSize: number | null;
  sizeBytes: number | null;
}
export interface ScannedModel {
  id: string;
  name: string;
  path: string;
  sizeBytes: number;
  quantization: string | null;
  architecture: string | null;
  contextLength: number | null;
  isAuxiliary: boolean;
  exposed: boolean;
  modifiedAt: string | null;
  error?: string | null;
  split?: boolean;
  modelDefaults?: ModelDefaults;
  capabilities?: ModelCapabilities;
  memoryMetadata?: ModelMemoryMetadata;
}
export interface Slot {
  id: number;
  modelId: string;
  state: string;
  promptTokens: number | null;
  generatedTokens: number | null;
  tokensPerSecond: number | null;
}
export type MemoryKind = "dedicated" | "unified" | "unknown";
export interface GpuStats {
  id?: string;
  memoryKind?: MemoryKind;
  memoryAvailableBytes?: number | null;
  name: string;
  usagePercent: number | null;
  memoryUsedBytes: number | null;
  memoryTotalBytes: number | null;
  temperatureC: number | null;
  powerWatts: number | null;
  powerAccess?: "required" | "enabled" | "unavailable";
}
export interface DownloadJob {
  id: string;
  repo: string;
  file: string;
  revision: string;
  state: string;
  downloadedBytes: number;
  totalBytes: number | null;
  bytesPerSecond: number | null;
  sha256: string | null;
  error: string | null;
  path: string | null;
}
export interface HubModel {
  id: string;
  downloads: number;
  likes: number;
  lastModified: string | null;
  tags: string[];
}
export interface HubFile {
  localPath?: string | null;
  localMatch?:
    | "receipt"
    | "name-size"
    | "destination"
    | "destination-conflict"
    | null;
  unsupportedReason?: string | null;
  name: string;
  sizeBytes: number | null;
  sha256: string | null;
  revision: string;
  isAuxiliary: boolean;
}
export interface HubSearchPage {
  models: HubModel[];
  nextCursor: string | null;
}
export interface LogEntry {
  timestamp: string;
  level: string;
  message: string;
}
export interface AppSnapshot {
  timestamp: string;
  runner: {
    state: string;
    active?: boolean;
    safetyStopped?: boolean;
    endpoint: string;
    version: string | null;
    pid: number | null;
    latencyMs: number | null;
    error: string | null;
    runtimePath: string | null;
  };
  system: {
    hostname: string;
    os: string;
    cpuName: string;
    cpuPercent: number;
    memoryUsedBytes: number;
    memoryTotalBytes: number;
    memoryTopology?: MemoryKind;
    gpu: GpuStats | null;
  };
  models: RunnerModel[];
  slots: Slot[];
  metrics: {
    generationTokensPerSecond: number | null;
    promptTokensPerSecond: number | null;
    requestsProcessing: number | null;
    requestsDeferred: number | null;
    totalGeneratedTokens: number | null;
    source: string | null;
  };
  downloads: DownloadJob[];
  downloadQueueReady?: boolean;
  downloadQueueError?: string | null;
  library: ScannedModel[];
  logs: LogEntry[];
}

export interface NetworkApiKey { scope: "lan" | "https"; id: string; name: string; prefix: string; createdAt: string; rotatedAt: string | null }
export interface IssuedApiKey { key: NetworkApiKey; secret: string }
export interface ConnectionSetupStatus { sshListening: boolean; sshInstalled: boolean; sshTailscaleAllowed?: boolean | null; tailscaleBeforeLogin?: boolean | null; platform: string; tailscaleInstalled: boolean; tailscaleState: string; tailscaleIp: string | null; tailscaleAuthUrl: string | null; tailscaleError: string | null }
