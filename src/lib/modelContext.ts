import type { ModelProfile, ScannedModel } from "./types";

/** Policy sentinel, never a token budget. Zero remains the declared Model limit. */
export const AUTO_CONTEXT = 1;
export const AUTO_CONTEXT_LABEL = "Auto (determined when loaded)";
export const AUTO_CONTEXT_STATUS = "Auto context (determined when loaded)";
export const isAutoContext = (profile: Pick<ModelProfile, "contextSize">, defaultContext: number) =>
  (profile.contextSize ?? defaultContext) === AUTO_CONTEXT;

// llama.cpp's context argument is a signed 32-bit token count. A missing or
// malformed header must stay unknown, rather than becoming a fabricated limit.
export function declaredModelContext(
  value: number | null | undefined
): number | null {
  return typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value > 0 &&
    value <= 2_147_483_647
    ? value
    : null;
}

export function resolveContextSize(
  configured: number,
  modelContext?: number | null
): number | null {
  return configured === AUTO_CONTEXT ? null : declaredModelContext(configured === 0 ? modelContext : configured);
}

/** Auto is resolved only after fitting; zero uses Model limit; null inherits. */
export function resolveModelContext(
  profile: Pick<ModelProfile, "contextSize">,
  defaultContext: number,
  model?: Pick<ScannedModel, "contextLength">
): number | null {
  const configured = profile.contextSize ?? defaultContext;
  const resolved = resolveContextSize(configured, model?.contextLength);
  const modelLimit = declaredModelContext(model?.contextLength);
  // The shared app default must also fit models with a smaller declared
  // window. Explicit profile allocations remain deliberate overrides.
  return profile.contextSize == null && resolved !== null && modelLimit !== null
    ? Math.min(resolved, modelLimit)
    : resolved;
}

export function contextLabel(tokens: number | null, automatic = false): string {
  if (tokens !== null) return `${tokens.toLocaleString()} tokens`;
  return automatic ? AUTO_CONTEXT_LABEL : "Not reported";
}
