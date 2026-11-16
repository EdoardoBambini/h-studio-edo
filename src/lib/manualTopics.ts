import type { IconName } from "../icons";

export const manualTopics: Record<string, {icon: IconName; description: string}> = {
  "First conversation": {icon: "message", description: "Download a model, choose it and send your first message"},
  "Navigating the app": {icon: "compass", description: "Use pages, sidebars and history, and choose your appearance"},
  "Finding and managing models": {icon: "model", description: "Choose files, manage downloads and use existing model folders"},
  "Model settings and variants": {icon: "apiProfile", description: "Set context, devices, sampling and model lifetime"},
  "Using the chat": {icon: "compose", description: "Manage conversations, projects and remote models"},
  "Tools, permissions and skills": {icon: "hand", description: "Choose what the agent can do and when it asks for approval"},
  "Extensions: plugins and skills": {icon: "blocks", description: "Install, connect and manage plugins and skills"},
  "Context and token usage": {icon: "layers", description: "Understand the context ring, usage and automatic compaction"},
  "Connecting a harness": {icon: "network", description: "Use your models from another harness"},
  "Chat from another device": {icon: "chatSharing", description: "Open this computer’s chats over LAN or Tailscale"},
  "Startup and closing the app": {icon: "monitor", description: "Set startup behavior and availability before login"},
  "Performance and memory": {icon: "memory", description: "Read resource usage and configure memory protection"},
  "Updates and data": {icon: "download", description: "Update the app and keep your models and conversations"},
  "Troubleshooting": {icon: "help", description: "Find the next step for a loading, connection or tool error"},
};
