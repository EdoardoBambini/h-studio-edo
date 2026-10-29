export interface AgentConfig {
  permissionMode: "ask" | "fullAccess";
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
}
export interface AgentSession {
  id: string;
  title: string;
  projectDirectory: string;
  profileAlias: string;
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
