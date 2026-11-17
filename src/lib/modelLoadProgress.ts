export type ModelLoadStage = "model" | "projector" | "draft";

/** Percentages are native counters, never elapsed-time estimates. */
export function loadPercent(value?: number | null): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= 100
    ? Math.floor(value) : undefined;
}

/** Auxiliary weights have their own counter; do not imply a combined total. */
export function modelLoadSuffix(value?: number | null, stage?: ModelLoadStage | null): string {
  const percent = loadPercent(value);
  const part = stage === "projector" ? "Vision projector" : stage === "draft" ? "Draft model" : "";
  return `${part ? ` · ${part}` : ""}${percent === undefined ? "" : ` ${percent}%`}`;
}
