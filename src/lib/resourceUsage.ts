/** Disjoint chart segments. Unknown attribution must never become a false 0. */
export function resourceSegments(usedPercent: number | null | undefined, appPercent?: number | null) {
  const finite = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);
  const used = finite(usedPercent) ? Math.max(0, Math.min(100, usedPercent)) : null;
  // Independently sampled counters (or compressed footprint on macOS) can
  // disagree. Show the measured overall total until they form a valid split.
  const split = used != null && finite(appPercent) && appPercent >= 0 && appPercent <= used;
  const app = split ? appPercent : null;
  return { used, app, system: used == null ? null : app == null ? used : used - app };
}

export function memoryPercent(bytes: number | null | undefined, total: number | null | undefined): number | null {
  return typeof bytes === "number" && Number.isFinite(bytes) && bytes >= 0 &&
    typeof total === "number" && Number.isFinite(total) && total > 0
    ? 100 * bytes / total : null;
}

export function memoryAttributionDescription(accounting?: "proportional" | "footprint" | "private" | null): string {
  const scope = "Provider and its child processes; includes the desktop app when it owns the provider.";
  switch (accounting) {
    case "proportional": return `${scope} Shared resident pages are apportioned between processes.`;
    case "footprint": return `${scope} Physical footprint includes memory charged to Metal.`;
    case "private": return `${scope} Private resident memory; shared pages remain in System.`;
    default: return scope;
  }
}

export function gpuMemoryAttributionDescription(accounting?: "private-resident-lower-bound" | null): string | undefined {
  return accounting === "private-resident-lower-bound"
    ? "Private resident GPU memory of hStudio and its model processes (a conservative lower bound). Shared GPU buffers remain in System to avoid counting them more than once."
    : undefined;
}
