import type { AppSnapshot, ModelProfile, ScannedModel, Settings } from "./types";
import type { FitHardware } from "./discovery";
import type { MemoryOptions } from "./modelMemory";
import { effectiveRuntimeDevices, resolveRuntimeSelection, type RuntimeDeviceReport } from "./runtimeDevices";
import { AUTO_CONTEXT, isAutoContext, resolveModelContext } from "./modelContext";

/** Use the selected accelerator's capacity, rather than silently estimating
 * against whichever GPU happens to be the largest Home telemetry card. */
export function memoryConfiguration(
  settings: Settings,
  profile: ModelProfile | null,
  report: RuntimeDeviceReport | null,
  system: AppSnapshot["system"] | null,
): { options: MemoryOptions; hardware: FitHardware | null; deviceReason: string } {
  const device = profile?.device ?? settings.device;
  const identities = profile?.device == null ? settings.deviceIdentities : profile.deviceIdentities;
  const selected = resolveRuntimeSelection(report, device, identities);
  const devices = selected === null ? [] : effectiveRuntimeDevices(report, selected);
  const backend = device === "none" ? "cpu" : devices.length === 1 ? devices[0].backend : !device ? report?.recommended?.backend : undefined;
  const options: MemoryOptions = {
    backend: backend === "cpu" || backend === "metal" || backend === "cuda" || backend === "vulkan" ? backend : "unknown",
    flashAttention: profile?.flashAttention ?? (profile?.draft?.specType === "draft-dflash" || profile?.draft?.specType === "draft-dspark" ? "on" : "auto"),
    batchSize: 512, microBatchSize: 256, cacheTypeK: "f16", cacheTypeV: "f16", useMmap: true,
    mtpEnabled: profile?.draft?.specType === "draft-mtp",
  };
  if (!system || options.backend === "cpu") return { options, hardware: system, deviceReason: "" };
  const reason = selected === null ? "The selected physical device is unavailable."
    : devices.length > 1 ? "Per-device memory fit is not confirmed for a multi-GPU allocation."
    : !report ? "Device selection is being checked." : "";
  if (devices.length !== 1) return { options, hardware: {...system, memoryTopology: "unknown", gpu: null}, deviceReason: reason };
  const runtime = devices[0], physical = system.gpu;
  const pci = runtime.hardwareId?.replace(/^pci:/, "");
  const matches = !!physical && (pci ? physical.id?.endsWith(pci) : physical.name === runtime.name);
  const capacity = runtime.totalMemoryMib && Number.isSafeInteger(runtime.totalMemoryMib)
    ? runtime.totalMemoryMib * 1024 ** 2 : null;
  const gpu = matches ? physical : {
    memoryKind: runtime.memoryKind,
    memoryTotalBytes: capacity,
    memoryUsedBytes: null,
  };
  return { options, hardware: {...system, memoryTopology: runtime.memoryKind === "unified" || runtime.memoryKind === "dedicated" ? runtime.memoryKind : matches ? system.memoryTopology : "unknown", gpu}, deviceReason: reason };
}

/** Match the preset's inherited context and physical draft device. Ordinals
 * saved before a driver enumeration change must not merge different GPU pools. */
export function profileMemoryConfiguration(
  settings: Settings, profile: ModelProfile, report: RuntimeDeviceReport | null,
  system: AppSnapshot["system"] | null, model: ScannedModel, library: ScannedModel[],
) {
  const config = memoryConfiguration(settings, profile, report, system);
  const contextTokens = isAutoContext(profile, settings.contextSize) ? AUTO_CONTEXT : resolveModelContext(profile, settings.contextSize, model) ?? 0;
  if (profile.projectorPath) {
    config.options.projector = {
      metadata: library.find(file => file.path === profile.projectorPath)?.memoryMetadata ?? null,
    };
  }
  if (profile.lora) config.options.lora = true;
  if (profile.draft?.embedded) {
    config.options.embeddedMtp = true;
    return {...config, contextTokens};
  }
  if (!profile.draft) return {...config, contextTokens};
  const primaryValue = profile.device ?? settings.device;
  const primaryIdentities = profile.device == null ? settings.deviceIdentities : profile.deviceIdentities;
  const draftValue = profile.draft.device ?? primaryValue;
  const draftIdentities = profile.draft.device == null ? primaryIdentities : profile.draft.deviceIdentities;
  const primary = resolveRuntimeSelection(report, primaryValue, primaryIdentities);
  const draft = resolveRuntimeSelection(report, draftValue, draftIdentities);
  const primaryDevices = primary === null ? [] : effectiveRuntimeDevices(report, primary);
  const draftDevices = draft === null ? [] : effectiveRuntimeDevices(report, draft);
  const sameGpu = primaryDevices.length === 1 && draftDevices.length === 1 && primaryDevices[0].id === draftDevices[0].id;
  const cpu = draft === "none" || (draft === "" && report?.recommended?.backend === "cpu");
  const options: MemoryOptions = {...config.options, draft: {
    metadata: library.find(file => file.path === profile.draft!.modelPath)?.memoryMetadata ?? null,
    contextTokens: contextTokens > AUTO_CONTEXT ? contextTokens : undefined,
    gpuLayers: cpu ? "0" : sameGpu ? profile.draft.gpuLayers ?? "auto" : "auto",
    backend: cpu ? "cpu" : sameGpu ? config.options.backend : "unknown",
    mode: profile.draft.specType,
  }};
  return {...config, options, contextTokens};
}
