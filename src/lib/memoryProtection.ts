import type { MemoryProtectionMode, Settings } from "./types";

export const MEMORY_PROTECTION_MODES = ["off", "relaxed", "balanced", "strict", "custom"] as const;
export const MEMORY_MODE_LABELS: Record<MemoryProtectionMode, string> = {
  off: "Off", relaxed: "Relaxed", balanced: "Balanced", strict: "Strict", custom: "Custom",
};
export const MEMORY_MODE_DESCRIPTIONS: Record<MemoryProtectionMode, string> = {
  off: "Disable hStudio's load budgets and allocation-error recovery",
  relaxed: "Load models with a smaller memory reserve for other applications",
  balanced: "Balance model loading with headroom for the desktop and other applications",
  strict: "Leave more memory for the desktop and other applications when loading models",
  custom: "Set your own reserves and limits for model loading",
};

const MiB = 1024 ** 2;
const GiB = 1024 ** 3;
const PRESETS = {
  relaxed: { first: 85, rest: 90, ramReserve: 0, vramReserve: 0 },
  balanced: { first: 75, rest: 85, ramReserve: 2 * GiB, vramReserve: GiB },
  strict: { first: 65, rest: 85, ramReserve: 4 * GiB, vramReserve: 2 * GiB },
} as const;
export type MemoryPool = "ram" | "vram";
export interface MemoryPoolPolicy { reserveBytes: number; limitBytes: number }

/** Display and mutation previews use the same layered policy as the native
 * resolver. The owner still validates actual allocations at Save/load time. */
export function memoryPoolPolicy(settings: Settings, pool: MemoryPool, totalBytes: number | null | undefined): MemoryPoolPolicy | undefined {
  if (!totalBytes || !Number.isFinite(totalBytes) || totalBytes <= 0 || settings.memoryProtectionMode === "off") return undefined;
  if (pool === "ram" && totalBytes < 512 * MiB) return undefined;
  const mode = settings.memoryProtectionMode || "balanced";
  const preset = mode === "custom" ? PRESETS.balanced : PRESETS[mode];
  const custom = mode === "custom";
  const reserveBytes = pool === "ram"
    ? custom ? settings.memoryReserveMib ? settings.memoryReserveMib * MiB : Math.min(Math.max(2 * GiB, Math.floor(totalBytes / 10)), Math.floor(totalBytes / 4))
      : Math.min(preset.ramReserve, Math.floor(totalBytes / 4))
    : custom ? settings.vramReserveMib ? settings.vramReserveMib * MiB : Math.min(GiB, Math.floor(totalBytes / 4))
      : Math.min(preset.vramReserve, Math.floor(totalBytes / 4));
  const maximum = totalBytes - reserveBytes;
  if (maximum < 256 * MiB) return undefined;
  const requested = pool === "ram" ? settings.runnerMemoryLimitMib : settings.runnerVramLimitMib;
  const first = Math.min(totalBytes, 16 * GiB);
  const automatic = pool === "ram"
    ? Math.floor((first * preset.first + (totalBytes - first) * preset.rest) / 100)
    : maximum;
  return { reserveBytes, limitBytes: Math.min(maximum, custom && requested ? requested * MiB : automatic) };
}

/** Unknown capacity stays a symbolic policy, rather than an invented budget.
 * Saved Custom values have no runtime effect while a preset or Off is selected. */
export function memoryPoolPolicyKey(settings: Settings, pool: MemoryPool, totalBytes?: number | null): string {
  const mode = settings.memoryProtectionMode || "balanced";
  if (mode === "off") return "off";
  const resolved = memoryPoolPolicy(settings, pool, totalBytes);
  if (resolved) return JSON.stringify(resolved);
  if (mode !== "custom") return mode;
  const values = pool === "ram"
    ? [settings.memoryReserveMib, settings.runnerMemoryLimitMib]
    : [settings.vramReserveMib, settings.runnerVramLimitMib];
  if (pool === "vram" && values.every(value => value === 0)) return "balanced";
  return `custom:${values.join(":")}`;
}

/** Native Metal fitting also keeps a minimum device working-set margin. */
export function memoryDeviceFitMarginMib(settings: Settings): number {
  switch (settings.memoryProtectionMode) {
    case "off": case "relaxed": return 0;
    case "strict": return 2048;
    case "custom": return 1024;
    default: return 1024;
  }
}
