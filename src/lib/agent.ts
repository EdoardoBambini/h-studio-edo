export interface AgentConfig {
  systemPrompt: string;
  systemPromptVersion?: number;
  permissionMode: "ask" | "fullAccess";
  // Legacy serialized fields; the native agent keeps these capabilities on.
  projectFiles: boolean;
  editFiles: boolean;
  shell: boolean;
  internet: boolean;
  skills: boolean;
  searxngUrl: string;
  maxSteps: number;
  reasoningEffort: string | null;
  skillDirectories: string[];
}
export interface AgentToolCall {
  id: string;
  name: string;
  arguments: string;
}
export interface AgentMessage {
  turnStartedAtMs?: number;
  turnDurationMs?: number;
  turnStatus?: string;
  id: string;
  role: string;
  content: string;
  reasoning?: string;
  toolName?: string;
  toolCallId?: string;
  toolCalls?: AgentToolCall[];
}
export interface AgentUsage {
  promptTokens: number;
  completionTokens: number;
  lastPromptTokens: number;
  requests: number;
  reportedRequests?: number;
  unreportedRequests?: number;
  lastUsageReported?: boolean;
  lastCompletionTokens?: number;
  reasoningTokens?: number;
  cachedPromptTokens?: number;
  lastRequestCompleted?: boolean;
}
export interface AgentSession {
  id: string;
  title: string;
  projectDirectory: string;
  profileAlias: string;
  externalModelId?: string | null;
  config: AgentConfig;
  messages: AgentMessage[];
  status: string;
  createdAt: string;
  updatedAt: string;
  usage: AgentUsage;
  lastError: string | null;
  contextStart: number;
  contextSummary: string;
}
export interface AgentApproval {
  id: string;
  toolName: string;
  arguments: unknown;
  explanation: string;
}
export interface AgentEvent {
  sessionId: string;
  runId: string;
  kind: string;
  text?: string;
  approval?: AgentApproval;
}
export interface AgentEstimate {
  coreTokens: number;
  toolTokens: number;
  skillIndexTokens: number;
  totalOverheadTokens: number;
  conversationTokens: number;
  method: string;
  exact?: boolean;
  requestTokens?: number;
  templateTokens?: number;
  tools: string[];
  featureTokens?: Partial<
    Record<
      "projectFiles" | "editFiles" | "shell" | "internet" | "skills",
      number
    >
  >;
}
export interface AgentSkill {
  id: string;
  name: string;
  description: string;
  source: string;
  estimatedLoadTokens: number;
}

export const agentIsWorking = (status?: string) =>
  status === "running" ||
  status === "approval" ||
  status === "awaiting_approval";

export function contextOccupancy(
  context: number | null,
  estimate: AgentEstimate | null,
  draft: string
) {
  const tokens = estimate
    ? (estimate.requestTokens ??
        estimate.totalOverheadTokens + estimate.conversationTokens) +
      Math.ceil(new TextEncoder().encode(draft).length / 3)
    : null;
  return {
    tokens,
    fraction:
      tokens === null || context === null || context <= 0
        ? null
        : tokens / context,
  };
}

export function verifyPermissionChange(
  saved: AgentSession,
  mode?: AgentConfig["permissionMode"]
) {
  if (mode && saved.config.permissionMode !== mode)
    throw new Error(
      "The desktop process did not apply this permission mode. Rebuild and restart Llama Deck."
    );
}
export function toolEventLabel(text?: string): string {
  if (!text) return "Using a tool";
  try {
    const value: unknown = JSON.parse(text);
    if (
      value &&
      typeof value === "object" &&
      "name" in value &&
      typeof value.name === "string"
    )
      return humanTool(value.name);
    return "Using a tool";
  } catch {
    return /^[a-zA-Z0-9_ -]{1,80}$/.test(text)
      ? humanTool(text)
      : "Using a tool";
  }
}
export function humanTool(name: string): string {
  return name
    .replace(/_/g, " ")
    .replace(/^./, (letter) => letter.toUpperCase());
}
export function safeExternalUrl(value: string): string | null {
  try {
    const url = new URL(value);
    return ["https:", "http:"].includes(url.protocol) &&
      !url.username &&
      !url.password
      ? url.href
      : null;
  } catch {
    return null;
  }
}
export function sessionLabel(
  session: Pick<AgentSession, "projectDirectory">
): string {
  return (
    session.projectDirectory.split(/[\\/]/).filter(Boolean).at(-1) ||
    "No project"
  );
}
export function approvalPreview(approval: AgentApproval): string {
  return JSON.stringify(approval.arguments, null, 2);
}

/** Credentials stay in the native provider store, never in chat history. */
export interface AgentExternalModel {
  id: string;
  providerId: string;
  providerName: string;
  baseUrl: string;
  modelId: string;
  displayName: string;
  contextTokens: number | null;
  reasoningEffortLevels: string[];
  hasApiKey: boolean;
  headerNames: string[];
}
export interface AgentExternalModelInput {
  id?: string;
  providerId: string;
  providerName: string;
  baseUrl: string;
  apiKey?: string | null;
  headers?: Record<string, string>;
  modelId: string;
  displayName: string;
  contextTokens?: number | null;
  reasoningEffortLevels?: string[];
}
