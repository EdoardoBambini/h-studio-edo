export type RuntimeBackend = "metal" | "cuda" | "hip" | "vulkan" | "sycl" | "cpu" | "other";

export interface RuntimeDevice {
  id: string;
  name: string;
  backend: RuntimeBackend;
  vendor: string;
  memoryKind?: "dedicated" | "unified" | "unknown";
}

export interface RuntimeDeviceReport {
  devices: RuntimeDevice[];
  warning: string | null;
  recommended?: {backend: RuntimeBackend; deviceIds: string[]; name?: string};
  capabilities?: {amdVulkanWorkaround: boolean; cudaLargerLaunchQueues?: boolean};
}

export function runtimeBackendLabel(backend?: RuntimeBackend): string | undefined {
  return backend ? {metal: "Metal", cuda: "CUDA", hip: "ROCm", vulkan: "Vulkan", sycl: "SYCL", cpu: "CPU", other: undefined}[backend] : undefined;
}

export function runtimeAutoLabel(report: RuntimeDeviceReport | null): string {
  const backend = runtimeBackendLabel(report?.recommended?.backend);
  return backend ? `Auto — ${backend}` : "Auto";
}

function selectedIds(value: string): string[] {
  return [...new Set(value.split(",").map(id => id.trim()).filter(Boolean))];
}

/** Resolve an explicit list or the host's real Auto recommendation. Unknown
 * IDs remain unknown instead of being reassigned to a different accelerator. */
export function effectiveRuntimeDevices(report: RuntimeDeviceReport | null, value: string, inherit = ""): RuntimeDevice[] {
  if (!report) return [];
  const selected = value || inherit;
  if (selected === "none") return [];
  const ids = selected ? selectedIds(selected) : report.recommended?.deviceIds || [];
  const devices = ids.map(id => report.devices.find(device => device.id === id)).filter((device): device is RuntimeDevice => !!device);
  return devices.length === ids.length ? devices : [];
}

export function runtimeInheritedLabel(report: RuntimeDeviceReport | null, value: string): string {
  if (!value) return runtimeAutoLabel(report);
  if (value === "none") return "CPU only";
  const devices = effectiveRuntimeDevices(report, value);
  return devices.length === 1 ? `${devices[0].name} · ${devices[0].id}` : value;
}

export function runtimeSelectionAvailable(report: RuntimeDeviceReport | null, value: string): boolean {
  if (!value || value === "none") return true;
  if (!report) return false;
  const ids = selectedIds(value);
  return ids.length > 0 && ids.every(id => report.devices.some(device => device.id === id));
}

export function supportsAmdVulkanWorkaround(report: RuntimeDeviceReport | null, value: string, inherit = ""): boolean {
  if (report?.capabilities?.amdVulkanWorkaround === false) return false;
  return effectiveRuntimeDevices(report, value, inherit).some(device => device.backend === "vulkan" && device.vendor?.toLowerCase() === "amd" && device.memoryKind === "dedicated");
}

type DeviceConfiguration = {
  device: string;
  modelProfiles: readonly {enabled: boolean; device: string | null; draft: {device: string | null} | null}[];
};

export function runtimeTweakAvailability(report: RuntimeDeviceReport | null, configuration: DeviceConfiguration) {
  const selections = [{value: configuration.device, inherit: ""}];
  for (const profile of configuration.modelProfiles) {
    if (!profile.enabled) continue;
    selections.push({value: profile.device || "", inherit: configuration.device});
    if (profile.draft) selections.push({value: profile.draft.device || "", inherit: profile.device || configuration.device});
  }
  return {
    amdVulkanWorkaround: selections.some(({value, inherit}) => supportsAmdVulkanWorkaround(report, value, inherit)),
    cudaLargerLaunchQueues: report?.capabilities?.cudaLargerLaunchQueues !== false && selections.some(({value, inherit}) =>
      effectiveRuntimeDevices(report, value, inherit).filter(device => device.backend === "cuda").length >= 2),
  };
}
