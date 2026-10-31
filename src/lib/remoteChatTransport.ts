// The web entry opts into a small chat API. The desktop preview never invokes it.
let remote = false;
let sessionEpoch = 0;
export const advanceRemoteChatSession = () => { sessionEpoch++; };
export const enableRemoteChatTransport = () => { remote = true; };
export const isRemoteChat = () => remote;

export const CHAT_COMMANDS = new Set([
  "agent_sessions", "agent_session", "agent_draft", "agent_create",
  "agent_configure", "agent_rename", "agent_external_models",
  "agent_save_external_model", "agent_delete_external_model", "agent_delete",
  "agent_estimate", "agent_skills", "agent_pending_approval", "agent_send",
  "agent_cancel", "agent_approve", "start_runner",
]);

export async function chatResponse<T>(response: Response, requestEpoch = sessionEpoch): Promise<T> {
  if (response.status === 401) {
    if (requestEpoch === sessionEpoch) window.dispatchEvent(new Event("llama-deck-chat-auth-required"));
    throw new Error("Pair this device again to continue.");
  }
  if (!response.ok) {
    const body = await response.text();
    let reason = body;
    try { const parsed = JSON.parse(body); reason = typeof parsed === "string" ? parsed : parsed.error || parsed.message || body; } catch { /* Plain HTTP error. */ }
    throw new Error(reason || `Request failed (${response.status}).`);
  }
  if (response.status === 204) return undefined as T;
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export async function remoteChatCall<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!CHAT_COMMANDS.has(command)) throw new Error("This control is only available in the desktop app.");
  const requestEpoch = sessionEpoch;
  return chatResponse<T>(await fetch(`/chat/api/${command}`, {
    method: "POST", credentials: "same-origin", headers: {"Content-Type": "application/json"}, body: JSON.stringify(args),
  }), requestEpoch);
}

export async function copyText(value: string) {
  if (navigator.clipboard?.writeText) {
    try { await navigator.clipboard.writeText(value); return; } catch { /* HTTP LAN pages use the selection fallback. */ }
  }
  const field = document.createElement("textarea");
  field.value = value;
  field.style.cssText = "position:fixed;opacity:0;pointer-events:none;top:0;left:0";
  document.body.appendChild(field);
  field.select();
  try { if (!document.execCommand("copy")) throw new Error("Copy is unavailable in this browser. Select and copy the text instead."); }
  finally { field.remove(); }
}
