import type { SystemServiceStatus } from "./types";

export type ServiceSetupPhase = "ready" | "checking" | "error" | "install";

export function serviceSetupPhase(
  native: boolean,
  status: SystemServiceStatus | null,
  checking: boolean,
  error: string | null,
): ServiceSetupPhase {
  if (!native) return "ready";
  if (error) return "error";
  if (!status) return checking ? "checking" : "error";
  if (!status.setupRequired) return "ready";
  return status.installed && status.controlReady ? "ready" : "install";
}
