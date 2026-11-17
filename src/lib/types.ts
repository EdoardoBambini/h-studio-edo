import type { ImageProfile } from "./imageProfiles";
export type OpenChatReference =
  | {kind: "file"; path: string; artifact: {id: string; fileName: string; mimeType: string; sizeBytes: number}}
  | {kind: "directory"; path: string; entries: {name: string; path: string; isDirectory: boolean; sizeBytes?: number}[]; truncated: boolean};
export interface DraftProfile {
  modelPath: string;
  specType: "draft-dflash" | "draft-simple" | "draft-mtp" | "draft-eagle3" | "draft-dspark";
  embedded?: boolean;
  draftMax: number;
  gpuLayers: string | null;
  device: string | null;
  deviceIdentities?: string[];
  sampling: "greedy" | "probabilistic";
}
export interface ModelProfile {
  discoveryDirectory?: string | null;
  /** The persisted settings for the model itself; other configurations are variants. */
  isDefault?: boolean;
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
  deviceIdentities?: string[];
  projectorPath?: string | null;
  visionMode?: "auto" | "manual" | "off" | null;
  accelerationMode?: "auto" | "manual" | "off" | null;
  lora?: { modelPath: string; scale: number } | null;
  draft: DraftProfile | null;
}
export interface LanAccessSettings {
  enabled: boolean;
  bindAddress: string;
  port: number;
  advertisedHost: string;
}
export interface RemoteChatSettings {
  enabled: boolean;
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
export interface BootIssue {
  id: string;
  title: string;
  message: string;
  scope: "startup" | "models" | "projects" | "storage";
  blocksNow: boolean;
  resourcePath?: string | null;
  guideUrl?: string | null;
  action?: {kind: "settings" | "guide" | "repair"; label: string; url: string} | null;
}
export interface BootDiagnostics { hostName: string; issues: BootIssue[] }
export interface RemoteChatUnavailable { title: string; message: string; guideUrl?: string | null; hostName?: string }
export interface RemoteChatBootstrap {
  settings: Settings;
  snapshot: AppSnapshot;
  externalModels: import("./agent").AgentExternalModel[];
  hostName: string;
}
export type StartPage = "overview" | "agent" | "library" | "discover" | "connections" | "integrations";
export type MemoryProtectionMode = "off" | "relaxed" | "balanced" | "strict" | "custom";
export interface Settings {
  modelConfigurationSchema?: number;
  chat: import("./agent").ChatSettings;
  theme: import("./theme").ThemePreference;
  startPage: StartPage;
  apiPort: number;
  runnerPath: string;
  modelDirectories: string[];
  downloadDirectory: string;
  runnerAutostart: boolean;
  appAutostart: boolean;
  startMinimized: boolean;
  closeToTray: boolean;
  contextSize: number;
  maxLoadedModels: number;
  modelIdleTimeoutSeconds: number;
  memoryProtectionMode: MemoryProtectionMode;
  memoryReserveMib: number;
  runnerMemoryLimitMib: number;
  vramReserveMib: number;
  runnerVramLimitMib: number;
  gpuLayers: string;
  device: string;
  deviceIdentities?: string[];
  vulkanMemoryWorkaround: "auto" | "on" | "off";
  cudaLargerLaunchQueues: boolean;
  modelProfiles: ModelProfile[];
  imageProfiles?: ImageProfile[];
  lanAccess: LanAccessSettings;
  sshAccess: {enabled: boolean; port: number};
  remoteChat: RemoteChatSettings;
  runnerBeforeLogin: boolean;
  bootDesktopStartup?: Pick<Settings, "appAutostart" | "startMinimized" | "runnerAutostart" | "closeToTray"> | null;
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
  imageInput?: boolean | null;
  embeddedMtp?: boolean | null;
  draftMethod?: DraftProfile["specType"] | null;
  imageOutput?: boolean | null;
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
  tensorLayerBytes?: number[] | null;
  tensorLayerMaxBytes?: number[] | null;
  tensorLayerFootprints?: {index:number;bytes:number;maxTensorBytes:number}[];
  tensorInputBytes?: number | null;
  tensorInputEmbeddingBytes?: number | null;
  tensorOutputBytes?: number | null;
  tensorOutputProjectionBytes?: number | null;
  tensorOutputMaxBytes?: number | null;
  tensorOtherBytes?: number | null;
  largestTensorBytes?: number | null;
  outputEmbeddingTied?: boolean | null;
  tensorFootprintComplete?: boolean;
  hasMtpProjection?: boolean;
  attentionHeadCounts?: number[] | null;
  attentionHeadCountsKv?: number[] | null;
  attentionKeyLengths?: number[] | null;
  attentionValueLengths?: number[] | null;
  slidingWindowPattern?: boolean[] | null;
  slidingWindowInterval?: number | null;
  attentionKeyLengthSwa?: number | null;
  attentionValueLengthSwa?: number | null;
  attentionKvLoraRank?: number | null;
  ropeDimensionCount?: number | null;
  attentionKeyLengthMla?: number | null;
  attentionValueLengthMla?: number | null;
  attentionSharedKvLayers?: number | null;
  feedForwardLength?: number | null;
  feedForwardLengths?: number[] | null;
  vocabSize?: number | null;
  slidingWindow: number | null;
  recurrentLayers?: boolean[] | null;
  fullAttentionInterval?: number | null;
  nextnPredictLayers?: number | null;
  ssmConvKernel?: number | null;
  ssmInnerSize?: number | null;
  ssmStateSize?: number | null;
  ssmGroupCount?: number | null;
  shortConvCache?: number | null;
  causalAttention?: boolean | null;
  decisionBlockCount?: number | null;
  wkvHeadSize?: number | null;
  tokenShiftCount?: number | null;
  attentionIndexerKeyLength?: number | null;
  attentionIndexerPoolSize?: number | null;
  attentionIndexerType?: number | null;
  attentionIndexerTypes?: number[] | null;
  attentionKvSourceMap?: number[] | null;
  attentionKvSourceLayers?: number[] | null;
  attentionIndexerSourceLayers?: number[] | null;
  attentionCompressionRatio?: number | null;
  attentionCompressionRatios?: number[] | null;
  hyperConnectionCount?: number | null;
  pleLayers?: number[] | null;
  pleConvKernel?: number | null;
  pleNgramSize?: number | null;
  kdaHeadDimension?: number | null;
  hasRecurrentState: boolean;
  hasPerLayerAttention: boolean;
}
export type ModelRole = "primary" | "projector" | "draft" | "adapter" | "embedding" | "unknown";
export interface ModelHeaderInspection extends ModelMemoryMetadata {
  capabilities?: ModelCapabilities;
  role?: ModelRole;
  roleSource?: string;
  architectureSource?: "gguf" | "metadata-namespace" | null;
  architectureError?: string | null;
  formatRole?: "image" | null;
  splitIssue?: string | null;
  tensorCount?: number;
  tensorInfoComplete?: boolean;
  compatibilityError?: string | null;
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
  loadProgress?: number;
  loadStage?: import("./modelLoadProgress").ModelLoadStage;
  id: string;
  name: string;
  path: string | null;
  state: string;
  contextSize: number | null;
  sizeBytes: number | null;
}
export interface ScannedModel {
  defaultConfigurationId?: string | null;
  configurationIds?: string[];
  id: string;
  name: string;
  path: string;
  sizeBytes: number;
  quantization: string | null;
  architecture: string | null;
  contextLength: number | null;
  isAuxiliary: boolean;
  role?: ModelRole;
  roleSource?: string;
  tensorCount?: number;
  tensorInfoComplete?: boolean;
  compatibilityError?: string | null;
  exposed: boolean;
  modifiedAt: string | null;
  error?: string | null;
  split?: boolean;
  downloadSha256?: string | null;
  marketplaceSourceId?: string | null;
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
  allocationBudgetBytes?: number | null;
  maxAllocationBytes?: number | null;
  name: string;
  usagePercent: number | null;
  hstudioUsagePercent?: number | null;
  hstudioMemoryBytes?: number | null;
  hstudioMemoryAccounting?: "private-resident-lower-bound" | null;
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
  marketplaceSourceId?: string | null;
  state: string;
  downloadedBytes: number;
  totalBytes: number | null;
  bytesPerSecond: number | null;
  verification?: { processedBytes: number; totalBytes: number; bytesPerSecond: number };
  component?: { index: number; count: number; file: string };
  sha256: string | null;
  error: string | null;
  path: string | null;
}
export interface HubModel {
  id: string;
  kind?: "image" | "text";
  pipelineTag?: string | null;
  downloads: number;
  likes: number;
  lastModified: string | null;
  tags: string[];
}
export interface HubFile {
  splitCount?: number;
  splitFiles?: { file: string; sizeBytes: number; sha256: string }[];
  localPath?: string | null;
  localMatch?:
    | "receipt"
    | "name-size"
    | "destination"
    | "destination-conflict"
    | null;
  unsupportedReason?: string | null;
  compatibilityError?: string | null;
  architectureError?: string | null;
  formatRole?: ModelHeaderInspection["formatRole"];
  splitIssue?: string | null;
  role?: ModelRole;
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
export interface AuxiliaryChoice {
  id: string;
  name: string;
  kind: "vision" | DraftProfile["specType"];
  sizeBytes: number;
  localPath?: string | null;
  embedded?: boolean;
}
export interface AuxiliaryChoices {
  recommended: string | null;
  candidates: AuxiliaryChoice[];
}
export interface ModelAuxiliaries {
  vision: AuxiliaryChoices;
  acceleration: AuxiliaryChoices;
}
export interface ProfileAuxiliaries {
  vision: AuxiliaryChoice | null;
  acceleration: AuxiliaryChoice | null;
  visionEnabledByDefault: boolean;
  accelerationEnabledByDefault: boolean;
}
export interface LogEntry {
  timestamp: string;
  level: string;
  message: string;
}
export interface ImageCatalogEntry {
  id: string;
  name: string;
  family: string;
  description: string;
  repo: string;
  file: string;
  license: string;
  sizeBytes: number;
  supportsEdit: boolean;
  width?: number;
  height?: number;
  repairNeeded?: boolean;
  components: ImageModelComponent[];
}
export interface ImageModelComponent {
  name: string;
  file?: string;
  kind: string;
  sizeBytes: number;
  tensorDataBytes?: number | null;
}
export interface ImageDownloadPackage {
  id: string;
  sizeBytes: number;
  components: ImageModelComponent[];
}
export interface ImageDownloadOption extends Pick<ImageCatalogEntry, "id" | "name" | "repo" | "file" | "sizeBytes" | "supportsEdit" | "components"> {
  revision: string;
  family?: string | null;
  width?: number | null;
  height?: number | null;
  completeCheckpoint?: boolean | null;
  packages?: ImageDownloadPackage[];
  reason?: string | null;
}
export type ImageBackend = "cpu" | "metal" | "vulkan";

export interface ImageJob {
  profileAlias: string;
  modelName: string;
  width: number;
  height: number;
}

export interface AppSnapshot {
  imageModels?: ImageCatalogEntry[];
  imageRuntimeReady?: boolean;
  imageBackends?: ImageBackend[];
  imageGpuCount?: number | null;
  timestamp: string;
  runner: {
    imageJob?: ImageJob | null;
    state: string;
    active?: boolean;
    ownerConnected?: boolean;
    endpoint: string;
    version: string | null;
    pid: number | null;
    latencyMs: number | null;
    error: string | null;
    runtimePath: string | null;
    mutation?: {
      busyAliases: string[];
      transitioningAliases: string[];
      activeRequests: number;
      catalogUpdating: boolean;
      unknownActivity: boolean;
    };
  };
  system: {
    hostname: string;
    os: string;
    cpuName: string;
    cpuPercent: number;
    hstudioCpuPercent?: number | null;
    hstudioMemoryBytes?: number | null;
    hstudioMemoryAccounting?: "proportional" | "footprint" | "private" | null;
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
export interface ConnectionSetupStatus { sshListening: boolean; sshInstalled: boolean; sshMode?: "tailscale" | "openssh" | "unavailable"; sshSetupSupported?: boolean; sshError?: string | null; sshTailscaleAllowed?: boolean | null; tailscaleBeforeLogin?: boolean | null; platform: string; tailscaleInstalled: boolean; tailscaleState: string; tailscaleIp: string | null; tailscaleAuthUrl: string | null; tailscaleError: string | null }
