export type RuntimeBackend = "metal" | "cuda" | "hip" | "vulkan" | "sycl" | "cpu" | "other";

export interface RuntimeDevice {
  id: string;
  name: string;
  backend: RuntimeBackend;
  vendor: string;
  memoryKind?: "dedicated" | "unified" | "unknown";
  totalMemoryMib?: number;
  freeMemoryMib?: number | null;
  identity?: string | null;
  hardwareId?: string | null;
  verification?: "enumerated" | "verified" | "failed" | "inconclusive" | "";
  verificationError?: string | null;
}

export interface RuntimeDeviceReport {
  devices: RuntimeDevice[];
  warning: string | null;
  recommended?: {backend: RuntimeBackend; deviceIds: string[]; name?: string};
  capabilities?: {vulkanMemoryWorkaround: boolean; cudaLargerLaunchQueues?: boolean};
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

/** Keep an explicit physical GPU selected if backend enumeration order changes.
 * Missing/ambiguous identities remain unavailable, never another GPU at the old ordinal. */
export function resolveRuntimeSelection(report: RuntimeDeviceReport | null, value: string, identities: readonly string[] = []): string | null {
  if (!value || value === "none" || !identities.length || !report) return value;
  const devices = identities.map(identity => report.devices.filter(device => device.identity === identity));
  return devices.every(matches => matches.length === 1) ? devices.map(matches => matches[0].id).join(",") : null;
}

export function runtimeSelectionIdentities(report: RuntimeDeviceReport | null, value: string): string[] {
  if (!report || !value || value === "none") return [];
  const devices = selectedIds(value).map(id => report.devices.find(device => device.id === id));
  return devices.every(device => !!device?.identity) ? devices.map(device => device!.identity!) : [];
}

/** Resolve an explicit list or the host's real Auto recommendation. Unknown
 * IDs remain unknown instead of being reassigned to a different accelerator. */
export function effectiveRuntimeDevices(report: RuntimeDeviceReport | null, value: string, inherit = "", identities: readonly string[] = [], inheritedIdentities: readonly string[] = []): RuntimeDevice[] {
  if (!report) return [];
  const selected = resolveRuntimeSelection(report, value || inherit, value ? identities : inheritedIdentities);
  if (selected === null) return [];
  if (selected === "none") return [];
  const ids = selected ? selectedIds(selected) : report.recommended?.deviceIds || [];
  const devices = ids.map(id => report.devices.find(device => device.id === id && device.verification !== "failed")).filter((device): device is RuntimeDevice => !!device);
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
  return ids.length > 0 && ids.every(id => report.devices.some(device => device.id === id && device.verification !== "failed"));
}

export function supportsVulkanMemoryWorkaround(report: RuntimeDeviceReport | null, value: string, inherit = ""): boolean {
  if (report?.capabilities?.vulkanMemoryWorkaround === false) return false;
  return effectiveRuntimeDevices(report, value, inherit).some(device => device.backend === "vulkan" && device.memoryKind !== "unified");
}

type DeviceConfiguration = {
  device: string;
  deviceIdentities?: string[];
  modelProfiles: readonly {enabled: boolean; device: string | null; deviceIdentities?: string[]; draft: {device: string | null; deviceIdentities?: string[]} | null}[];
};

export function runtimeTweakAvailability(report: RuntimeDeviceReport | null, configuration: DeviceConfiguration) {
  const resolve = (value: string, identities?: string[]) => resolveRuntimeSelection(report, value, identities) ?? "__unavailable_device_identity__";
  const inherited = resolve(configuration.device, configuration.deviceIdentities);
  const selections = [{value: inherited, inherit: ""}];
  for (const profile of configuration.modelProfiles) {
    if (!profile.enabled) continue;
    const selected = resolve(profile.device || "", profile.deviceIdentities);
    selections.push({value: selected, inherit: inherited});
    if (profile.draft) selections.push({value: resolve(profile.draft.device || "", profile.draft.deviceIdentities), inherit: selected || inherited});
  }
  return {
    vulkanMemoryWorkaround: selections.some(({value, inherit}) => supportsVulkanMemoryWorkaround(report, value, inherit)),
    cudaLargerLaunchQueues: report?.capabilities?.cudaLargerLaunchQueues !== false && selections.some(({value, inherit}) =>
      effectiveRuntimeDevices(report, value, inherit).filter(device => device.backend === "cuda").length >= 2),
  };
}
