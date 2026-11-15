import type { AgentMessage } from "./agent";
import type { ChatTurn } from "./chatTurns";
import { finalTurnMessage } from "./chatTurns";

export const VIRTUAL_TRANSCRIPT_MIN_TURNS = 24;

const textVersions = new WeakMap<AgentMessage, {content: string; reasoning?: string; value: string}>();
function textVersion(message: AgentMessage) {
  const cached = textVersions.get(message);
  if (cached?.content === message.content && cached.reasoning === message.reasoning) return cached.value;
  let hash = 2166136261;
  for (const text of [message.content, message.reasoning || ""]) {
    for (let index = 0; index < text.length; index++) hash = Math.imul(hash ^ text.charCodeAt(index), 16777619);
    hash = Math.imul(hash ^ 0, 16777619);
  }
  const value = `${message.content.length}:${message.reasoning?.length || 0}:${hash >>> 0}`;
  textVersions.set(message, {content: message.content, reasoning: message.reasoning, value});
  return value;
}

/** Lightweight layout identity, never an integrity/security check. No transcript
 * text is retained in the size cache; measurements remain advisory until the
 * row is laid out again. */
export function turnLayoutVersion(turn: ChatTurn, status: string) {
  const shape = (message: AgentMessage) => [message.id, textVersion(message),
    message.toolCalls?.map(call => `${call.id}:${call.name}:${call.arguments.length}`).join(",") || "",
    message.attachments?.map(file => `${file.id}:${file.fileName}`).join(",") || ""].join(":");
  return `${status}|${turn.user ? shape(turn.user) : ""}|${turn.messages.map(shape).join("|")}`;
}

function textHeight(text: string, width: number, size = 13) {
  const columns = Math.max(10, Math.floor(width / (size * .61)));
  let lines = 0;
  // Newlines and long unbroken strings need space too. This stays much cheaper
  // than mounting Markdown, syntax highlighting and all tool result nodes.
  for (const line of text.split("\n")) lines += Math.max(1, Math.ceil(line.length / columns));
  return lines * size * 1.5;
}

/** Initial full-range estimate. Visible rows replace it with actual measured
 * heights, so first-time jumps never need to reveal older chunks sequentially. */
export function estimateTurnHeight(turn: ChatTurn, status: string, width: number) {
  const usable = Math.max(100, width);
  const final = finalTurnMessage(turn, status);
  const expanded = !["idle", "cancelled"].includes(status);
  let height = 0;
  if (turn.user) {
    height += textHeight(turn.user.content, Math.max(80, usable * .78 - 24)) + 16 + 36;
    if (turn.user.content || turn.user.attachments?.length) height += 32;
    if (turn.user.attachments?.length) height += 120 * turn.user.attachments.length;
  }
  const work = turn.messages.some(message => message !== final || !!message.reasoning);
  if (work || turn.user?.turnDurationMs != null) height += 40;
  if (expanded) {
    for (const message of turn.messages) {
      if (message.role === "prompt_read") continue;
      if (message.role === "tool") continue;
      if (message.reasoning) height += 28;
      if (message.toolCalls?.length) height += 28;
      if (message.content && message !== final && message.role === "assistant") height += textHeight(message.content, usable) + 16;
      if (message.role === "model_load" || message.role === "compaction") height += 30;
    }
  }
  if (final) {
    height += textHeight(final.content, usable) + 56;
    if (final.attachments?.length) height += final.attachments.length * 180;
  }
  if (turn.user?.turnError || ["error", "cancelled", "interrupted"].includes(status)) height += 54;
  return Math.max(80, Math.ceil(height));
}
