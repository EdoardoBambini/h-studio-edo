import type { AppSnapshot, ModelProfile, ScannedModel, Settings } from "./types";

type Runner = AppSnapshot["runner"] | null | undefined;

/** These settings configure the router process itself, not an individual alias. */
export const PROCESS_RUNTIME_FIELDS = [
  "apiPort", "runnerPath", "amdVulkanWorkaround", "cudaLargerLaunchQueues",
] as const;
export const HOT_RUNTIME_FIELDS = ["contextSize", "modelIdleTimeoutSeconds", "gpuLayers", "device", "vramReserveMib", "memoryProtectionEnabled"] as const;
export type HotRuntimeField = (typeof HOT_RUNTIME_FIELDS)[number];

/** The empty API does not own a model router and can be replaced in place. */
export function runtimeConfigurationLocked(runner: Runner, running: boolean, busy = false) {
  if (busy || runner?.pid || runner?.mutation?.catalogUpdating) return true;
  if (!running) return false;
  return !["ready", "running"].includes(runner?.state || "") || runner?.ownerConnected === false;
}

/** Only aliases already exposed by the saved profile can interrupt existing work. */
export function profileMutationReason(profile: ModelProfile | undefined, runner: Runner, ownerUnavailableReason?: string): string | undefined {
  const activity = runner?.mutation;
  if (activity?.catalogUpdating) return "The model catalog is updating.";
  if (!profile?.enabled) return undefined;
  if (runner?.ownerConnected === false) return ownerUnavailableReason || "Wait until the provider connection is restored.";
  if (!runner?.pid) return undefined;
  if (!activity || activity.unknownActivity) return "Wait until the provider’s model activity can be checked.";
  if (activity.transitioningAliases.includes(profile.apiAlias))
    return `${profile.apiAlias} is loading or unloading. Wait for it to finish.`;
  if (activity.busyAliases.includes(profile.apiAlias))
    return `${profile.apiAlias} is processing a request. Wait for it to finish.`;
  return undefined;
}

const PROFILE_RUNTIME_FIELDS = [
  "apiAlias", "modelPath", "enabled", "contextSize", "reasoning", "reasoningBudget",
  "reasoningEffort", "temperature", "topP", "topK", "minP", "repeatPenalty",
  "gpuLayers", "device", "draft", "flashAttention", "fit",
] as const;

/** Display metadata can change without reloading the alias, even during inference. */
export function profileUpdateReason(previous: ModelProfile | undefined, next: ModelProfile, runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (runner?.mutation?.catalogUpdating) return "The model catalog is updating.";
  if (!previous?.enabled) return undefined;
  if (!PROFILE_RUNTIME_FIELDS.some(field => JSON.stringify(previous[field]) !== JSON.stringify(next[field]))) return undefined;
  return profileMutationReason(previous, runner, ownerUnavailableReason);
}

export function inferenceDefaultReason(field: HotRuntimeField, profiles: ModelProfile[], runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (runner?.mutation?.catalogUpdating) return "The model catalog is updating.";
  for (const profile of profiles) {
    if (!profile.enabled) continue;
    const inherited = field === "modelIdleTimeoutSeconds" || field === "vramReserveMib" || field === "memoryProtectionEnabled" ||
      (field === "contextSize" ? profile.contextSize == null : profile[field] == null);
    if (!inherited) continue;
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}

export const memoryFitHeadroom = (settings: Pick<Settings, "memoryProtectionEnabled" | "vramReserveMib">) =>
  settings.memoryProtectionEnabled !== false && settings.vramReserveMib ? settings.vramReserveMib : 1024;

/** Recheck at Save too: the provider can start or accept work while a settings draft is open. */
export function runtimeDraftReason(saved: Settings, draft: Settings, runner: Runner, running: boolean, ownerUnavailableReason?: string): string | undefined {
  if (runtimeConfigurationLocked(runner, running) && PROCESS_RUNTIME_FIELDS.some(field => saved[field] !== draft[field]))
    return "Stop the provider before applying runtime changes.";
  for (const field of HOT_RUNTIME_FIELDS) {
    if (saved[field] === draft[field]) continue;
    if ((field === "vramReserveMib" || field === "memoryProtectionEnabled") && memoryFitHeadroom(saved) === memoryFitHeadroom(draft)) continue;
    const reason = inferenceDefaultReason(field, saved.modelProfiles, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}

function modelFileFamily(path: string) {
  const windows = /^[a-z]:[\\/]/i.test(path) || /^\\\\/.test(path);
  const parts: string[] = [];
  for (const part of path.replaceAll("\\", "/").split("/")) {
    if (part === ".") continue;
    if (part === ".." && parts.length && parts.at(-1) !== "..") parts.pop();
    else parts.push(part);
  }
  let value = parts.join("/").replace(/-\d{5}-of-(\d{5})\.gguf$/i, "-*-of-$1.gguf");
  if (windows) value = value.toLowerCase();
  return value;
}

/** A split model's other shards and any primary/draft use belong to the same operation. */
export function profilesUsingModel(model: Pick<ScannedModel, "path">, profiles: ModelProfile[]) {
  const family = modelFileFamily(model.path);
  return profiles.filter(profile => modelFileFamily(profile.modelPath) === family ||
    (profile.draft && modelFileFamily(profile.draft.modelPath) === family));
}

export function modelDeletionReason(model: Pick<ScannedModel, "path"> | null, profiles: ModelProfile[], runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (!model) return undefined;
  // Removing an unrelated file does not change the running catalog.
  for (const profile of profilesUsingModel(model, profiles)) {
    if (!profile.enabled) continue;
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}
