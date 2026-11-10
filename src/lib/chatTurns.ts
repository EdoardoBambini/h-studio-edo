import type { AgentMessage } from "./agent";

export interface ChatTurn {
  id: string;
  user?: AgentMessage;
  messages: AgentMessage[];
}
export function groupChatTurns(messages: AgentMessage[]): ChatTurn[] {
  const turns: ChatTurn[] = [];
  for (const message of messages) {
    if (message.role === "user") {
      turns.push({ id: message.id, user: message, messages: [] });
    } else {
      if (!turns.length) turns.push({ id: message.id, messages: [] });
      turns[turns.length - 1].messages.push(message);
    }
  }
  return turns;
}
export function formatWorkDuration(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
}
export function finalTurnMessage(
  turn: ChatTurn,
  status: string
): AgentMessage | undefined {
  if (status !== "idle") return undefined;
  const last = turn.messages.at(-1);
  return last?.role === "assistant" &&
    (last.content.trim() || last.attachments?.length) &&
    !last.toolCalls?.length
    ? last
    : undefined;
}
