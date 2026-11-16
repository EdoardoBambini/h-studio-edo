import type { IconName } from "../icons";

export const SETTINGS_SECTIONS = [
  { id: "preferences", group: "general", title: "App preferences", icon: "settings", terms: "start page theme appearance light dark auto" },
  { id: "startup", group: "general", title: "Desktop startup", icon: "sun", terms: "login tray provider before login FileVault close launch boot" },
  { id: "downloads", group: "general", title: "Model downloads", icon: "download", terms: "folder directory download storage" },
  { id: "updates", group: "general", title: "App updates", icon: "download", terms: "version release update installation" },
  { id: "chat-sharing", group: "chat", title: "Chat sharing", icon: "chatSharing", terms: "remote LAN Tailscale browser pairing devices" },
  { id: "chat-instructions", group: "chat", title: "Instructions", icon: "file", terms: "system prompt model instructions" },
  { id: "chat-tools", group: "chat", title: "Tools", icon: "tools", terms: "read edit files terminal internet skills plugins tokens definitions" },
  { id: "chat-search", group: "chat", title: "Web search", icon: "globe", terms: "internet Exa SearXNG search provider server" },
  { id: "provider-defaults", group: "provider", title: "Provider defaults", icon: "cpu", terms: "text context memory GPU layers device acceleration Vulkan CUDA idle timeout models" },
  { id: "memory", group: "provider", title: "Memory protection", icon: "memory", terms: "RAM VRAM limit reserve strict balanced relaxed custom off" },
] as const satisfies readonly { id: string; group: string; title: string; icon: IconName; terms: string }[];
export type SettingsSectionId = typeof SETTINGS_SECTIONS[number]["id"];
export const SETTINGS_GROUPS = [
  { id: "general", title: "General", icon: "settings", description: "App preferences, startup, downloads and updates" },
  { id: "chat", title: "hChat", icon: "message", description: "Chat sharing, instructions and tools for all conversations" },
  { id: "provider", title: "Provider", icon: "cpu", description: "Inference defaults and memory protection" },
] as const;

export function searchSettingsSections(query: string) {
  const terms = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  return SETTINGS_SECTIONS.filter(item => terms.every(term =>
    `${item.title} ${SETTINGS_GROUPS.find(group => group.id === item.group)!.title} ${item.terms}`.toLocaleLowerCase().includes(term)));
}

export function settingsSection(value?: string) {
  return SETTINGS_SECTIONS.find(section => section.id === value)
    || SETTINGS_SECTIONS.find(section => section.group === value)
    || SETTINGS_SECTIONS[0];
}
