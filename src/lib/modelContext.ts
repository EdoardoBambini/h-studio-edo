import type { ModelProfile, ScannedModel } from "./types";

// llama.cpp's context argument is a signed 32-bit token count. A missing or
// malformed header must stay unknown, rather than becoming a fabricated limit.
export function declaredModelContext(
  value: number | null | undefined,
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
  modelContext?: number | null,
): number | null {
  return declaredModelContext(configured === 0 ? modelContext : configured);
}

/** Zero is the app's “Model maximum” policy; null profile fields inherit it. */
export function resolveModelContext(
  profile: Pick<ModelProfile, "contextSize">,
  defaultContext: number,
  model?: Pick<ScannedModel, "contextLength">,
): number | null {
  const configured = profile.contextSize ?? defaultContext;
  return resolveContextSize(configured, model?.contextLength);
}

export function contextLabel(tokens: number | null): string {
  return tokens === null
    ? "Model maximum · determined when loaded"
    : `${tokens.toLocaleString()} tokens`;
}
