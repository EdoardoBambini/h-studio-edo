import type { AppSnapshot, ModelProfile, ScannedModel, Settings } from "./types";
import { AUTO_CONTEXT } from "./modelContext";
import { effectiveRuntimeDevices, resolveRuntimeSelection, type RuntimeDeviceReport } from "./runtimeDevices";
import { memoryDeviceFitMarginMib, memoryPoolPolicyKey } from "./memoryProtection";
import type { ImageProfile } from "./imageProfiles";

type Runner = AppSnapshot["runner"] | null | undefined;

/** Image jobs retain their configuration association until completion;
 * names, public visibility and default output size only change future requests. */
export function imageConfigurationChangeReason(previous: ImageProfile | undefined, next: ImageProfile | undefined, runner: Runner): string | undefined {
  if (!runner?.imageJob) return undefined;
  if (!previous || !next || previous.apiAlias !== next.apiAlias || previous.imageModelId !== next.imageModelId)
    return "Wait for image generation to finish before making this change.";
  return undefined;
}

/** These settings configure the router process itself, not an individual alias. */
export const PROCESS_RUNTIME_FIELDS = [
  "apiPort", "runnerPath", "maxLoadedModels", "vulkanMemoryWorkaround", "cudaLargerLaunchQueues",
] as const;
export const HOT_RUNTIME_FIELDS = ["contextSize", "modelIdleTimeoutSeconds", "gpuLayers", "device", "vramReserveMib", "memoryProtectionMode"] as const;
export type HotRuntimeField = (typeof HOT_RUNTIME_FIELDS)[number];

/** The empty API does not own a model router and can be replaced in place. */
export function runtimeConfigurationLocked(runner: Runner, running: boolean, busy = false) {
  if (busy || runner?.pid || runner?.mutation?.catalogUpdating) return true;
  if (!running) return false;
  return !["ready", "running"].includes(runner?.state || "") || runner?.ownerConnected === false;
}

/** Local hChat can use a configuration even when it is hidden from harnesses. */
export function profileMutationReason(profile: ModelProfile | undefined, runner: Runner, ownerUnavailableReason?: string): string | undefined {
  const activity = runner?.mutation;
  if (activity?.catalogUpdating) return "The model catalog is updating.";
  if (!profile) return undefined;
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
  "apiAlias", "modelPath", "contextSize", "reasoning", "reasoningBudget",
  "reasoningEffort", "temperature", "topP", "topK", "minP", "repeatPenalty",
  "gpuLayers", "device", "draft", "projectorPath", "lora", "flashAttention", "fit",
] as const;

/** Display metadata can change without reloading the alias, even during inference. */
export function profileUpdateReason(previous: ModelProfile | undefined, next: ModelProfile, runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (runner?.mutation?.catalogUpdating) return "The model catalog is updating.";
  if (!previous) return undefined;
  if (!PROFILE_RUNTIME_FIELDS.some(field => JSON.stringify(previous[field] ?? null) !== JSON.stringify(next[field] ?? null))) return undefined;
  return profileMutationReason(previous, runner, ownerUnavailableReason);
}

export function inferenceDefaultReason(field: HotRuntimeField, profiles: ModelProfile[], runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (runner?.mutation?.catalogUpdating) return "The model catalog is updating.";
  for (const profile of profiles) {
    const inherited = field === "modelIdleTimeoutSeconds" || field === "vramReserveMib" || field === "memoryProtectionMode" ||
      (field === "contextSize" ? profile.contextSize == null : profile[field] == null);
    if (!inherited) continue;
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}

/** Memory-policy edits only reallocate profiles whose automatic native fit
 * actually uses that memory pool. Unknown hardware stays a native Save check. */
export function memoryFitUpdateReason(settings: Settings, runner: Runner, report: RuntimeDeviceReport | null | undefined,
  kind: "ram" | "vram" | "all", ownerUnavailableReason?: string): string | undefined {
  if (settings.memoryProtectionMode === "off") return undefined;
  for (const profile of settings.modelProfiles) {
    if (profile.fit === "off" ||
      ((profile.contextSize ?? settings.contextSize) !== AUTO_CONTEXT && (profile.gpuLayers ?? settings.gpuLayers) !== "auto")) continue;
    const selected = resolveRuntimeSelection(report || null, profile.device ?? settings.device,
      profile.device ? profile.deviceIdentities : settings.deviceIdentities);
    const devices = effectiveRuntimeDevices(report || null, profile.device || "", settings.device, profile.deviceIdentities, settings.deviceIdentities);
    const cpu = selected === "none" || (selected === "" && report?.recommended?.backend === "cpu") ||
      ((profile.gpuLayers ?? settings.gpuLayers) === "0" && (profile.contextSize ?? settings.contextSize) === AUTO_CONTEXT);
    const metal = devices.length === 1 && devices[0].backend === "metal" && devices[0].memoryKind === "unified";
    const ram = cpu || metal;
    const vram = !cpu && devices.length > 0 && devices.every(device => device.memoryKind === "dedicated" && (device.totalMemoryMib || 0) > 0);
    if ((kind === "ram" && !ram) || (kind === "vram" && !vram) || (kind === "all" && !ram && !vram)) continue;
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}

function memoryFitChangeReason(saved: Settings, draft: Settings, runner: Runner, report: RuntimeDeviceReport | null | undefined,
  ownerUnavailableReason?: string, systemTotalBytes?: number | null): string | undefined {
  for (const profile of saved.modelProfiles) {
    if (profile.fit === "off" ||
      ((profile.contextSize ?? saved.contextSize) !== AUTO_CONTEXT && (profile.gpuLayers ?? saved.gpuLayers) !== "auto")) continue;
    const selected = resolveRuntimeSelection(report || null, profile.device ?? saved.device,
      profile.device ? profile.deviceIdentities : saved.deviceIdentities);
    const devices = effectiveRuntimeDevices(report || null, profile.device || "", saved.device, profile.deviceIdentities, saved.deviceIdentities);
    const cpu = selected === "none" || (selected === "" && report?.recommended?.backend === "cpu") ||
      ((profile.gpuLayers ?? saved.gpuLayers) === "0" && (profile.contextSize ?? saved.contextSize) === AUTO_CONTEXT);
    const metal = devices.length === 1 && devices[0].backend === "metal" && devices[0].memoryKind === "unified";
    const ram = cpu || metal;
    const vram = !cpu && devices.length > 0 && devices.every(device => device.memoryKind === "dedicated" && (device.totalMemoryMib || 0) > 0);
    const changed = (ram && memoryPoolPolicyKey(saved, "ram", systemTotalBytes) !== memoryPoolPolicyKey(draft, "ram", systemTotalBytes)) ||
      (metal && memoryDeviceFitMarginMib(saved) !== memoryDeviceFitMarginMib(draft)) ||
      (vram && devices.some(device => memoryPoolPolicyKey(saved, "vram", device.totalMemoryMib! * 1024 ** 2) !==
        memoryPoolPolicyKey(draft, "vram", device.totalMemoryMib! * 1024 ** 2)));
    if (!changed) continue;
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}

/** Recheck at Save too: the provider can start or accept work while a settings draft is open. */
export function runtimeDraftReason(saved: Settings, draft: Settings, runner: Runner, running: boolean, ownerUnavailableReason?: string,
  report?: RuntimeDeviceReport | null, systemTotalBytes?: number | null): string | undefined {
  if (runtimeConfigurationLocked(runner, running) && PROCESS_RUNTIME_FIELDS.some(field => saved[field] !== draft[field]))
    return "Stop the provider before applying runtime changes.";
  for (const field of HOT_RUNTIME_FIELDS) {
    if (saved[field] === draft[field]) continue;
    if (field === "vramReserveMib" || field === "memoryProtectionMode") continue;
    const reason = inferenceDefaultReason(field, saved.modelProfiles, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return memoryFitChangeReason(saved, draft, runner, report, ownerUnavailableReason, systemTotalBytes);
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

/** A split model's other shards and any primary or auxiliary use belong to the same operation. */
export function profilesUsingModel(model: Pick<ScannedModel, "path">, profiles: ModelProfile[]) {
  const family = modelFileFamily(model.path);
  return profiles.filter(profile => modelFileFamily(profile.modelPath) === family ||
    (profile.draft?.modelPath && modelFileFamily(profile.draft.modelPath) === family) ||
    (profile.projectorPath && modelFileFamily(profile.projectorPath) === family) ||
    (profile.lora && modelFileFamily(profile.lora.modelPath) === family));
}

export function modelDeletionReason(model: Pick<ScannedModel, "path"> | null, profiles: ModelProfile[], runner: Runner, ownerUnavailableReason?: string): string | undefined {
  if (!model) return undefined;
  // Removing an unrelated file does not change the running catalog.
  for (const profile of profilesUsingModel(model, profiles)) {
    const reason = profileMutationReason(profile, runner, ownerUnavailableReason);
    if (reason) return reason;
  }
  return undefined;
}
