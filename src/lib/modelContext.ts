import type { ModelProfile, ScannedModel } from "./types";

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
  return declaredModelContext(configured === 0 ? modelContext : configured);
}

/** Zero uses the declared model limit; null profile fields inherit the app. */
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

export function contextLabel(tokens: number | null): string {
  return tokens === null
    ? "Model limit · determined when loaded"
    : `${tokens.toLocaleString()} tokens`;
}
