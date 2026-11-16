import type { IconName } from "../icons";
import type { ManualAction } from "./manual";
import { manualActionForLabel } from "./manual";

export interface ChatReferenceTarget {
  href: string;
  label: string;
  icon: IconName;
  aliases?: string[];
  /** Only unambiguous paths are linked in ordinary prose. */
  autoLink?: boolean;
}
export type ChatReferenceDestination =
  | {kind: "page"; id: ManualAction}
  | {kind: "skill" | "plugin" | "model" | "chat" | "project"; id: string};

const pageLabels: [string, IconName][] = [
  ["Home", "home"], ["Home → Overview", "home"], ["Home → API access", "apiProfile"],
  ["hChat", "message"], ["Models", "model"], ["Settings", "settings"],
  ["API access", "apiProfile"], ["How to connect", "network"], ["API access → How to connect", "network"],
  ["Extensions", "blocks"], ["Extensions → Plugins", "plug"], ["Extensions → Skills", "layers"],
  ["Provider control panel", "cpu"], ["Chat sharing", "chatSharing"],
  ["Settings → General", "settings"], ["Settings → App preferences", "settings"],
  ["Settings → Desktop startup", "play"], ["Settings → Memory protection", "shield"],
  ["Settings → Provider defaults", "cpu"], ["Settings → Chat sharing", "chatSharing"],
  ["Settings → hChat", "message"], ["Settings → Tools", "tools"],
  ["Settings → Instructions", "file"], ["Settings → Web search", "globe"],
];
const pageIds = new Set(pageLabels.map(([label]) => manualActionForLabel(label)));
export function chatReferenceHref(kind: ChatReferenceDestination["kind"], id: string): string {
  return `hstudio://${kind}/${encodeURIComponent(id)}`;
}
export function parseChatReference(href: string): ChatReferenceDestination | undefined {
  if (href.length > 2048 || !/^hstudio:\/\//.test(href)) return;
  try {
    const url = new URL(href);
    if (url.protocol !== "hstudio:" || url.username || url.password || url.port || url.search || url.hash || !/^\/[^/]+$/.test(url.pathname)) return;
    const id = decodeURIComponent(url.pathname.slice(1));
    if (!id || id.length > 512 || /[\u0000-\u001f\u007f]/.test(id)) return;
    if (url.hostname === "page") return pageIds.has(id as ManualAction) ? {kind: "page", id: id as ManualAction} : undefined;
    if (["skill", "plugin", "model", "chat", "project"].includes(url.hostname)) return {kind: url.hostname as Exclude<ChatReferenceDestination["kind"], "page">, id};
  } catch { /* Model-supplied navigation is always allowlisted. */ }
}
export const PAGE_CHAT_REFERENCES: ChatReferenceTarget[] = pageLabels.map(([label, icon]) => ({
  href: chatReferenceHref("page", manualActionForLabel(label)!), label, icon,
  aliases: label.includes(" → ") ? [label.replaceAll(" → ", " > "), label.replaceAll(" → ", " › ")] : undefined,
  autoLink: label.includes(" → "),
}));
export function extensionChatReference(entry: {kind: "skill" | "plugin"; id: string; name: string}): ChatReferenceTarget {
  const group = entry.kind === "skill" ? "Skills" : "Plugins";
  const path = `Extensions → ${group} → ${entry.name}`;
  return {href: chatReferenceHref(entry.kind, entry.id), label: entry.name, icon: entry.kind === "skill" ? "layers" : "plug",
    aliases: [path, path.replaceAll(" → ", " > "), path.replaceAll(" → ", " › ")], autoLink: true};
}
