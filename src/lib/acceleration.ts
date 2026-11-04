export type AccelerationBackend = "cuda" | "hip" | "sycl";
export type AccelerationPhase = "unavailable" | "available" | "downloading" | "installing" | "ready" | "error";

export interface AccelerationCandidate {
  id: string;
  backend: AccelerationBackend;
  title: string;
  description: string;
  downloadBytes: number;
  deviceNames: string[];
}

export interface AccelerationStatus {
  phase: AccelerationPhase;
  candidate: AccelerationCandidate | null;
  downloadedBytes: number;
  totalBytes: number;
  message: string | null;
  restartRequired: boolean;
}

export function accelerationBusy(status: AccelerationStatus | null): boolean {
  return status?.phase === "downloading" || status?.phase === "installing";
}

/** Only a verified, actionable offer may interrupt desktop startup. An error,
 * status check or already installed component should never open a new modal. */
export function shouldPromptAcceleration(status: AccelerationStatus | null, dismissed: boolean): boolean {
  return !dismissed && status?.phase === "available" && !!status.candidate?.id;
}

export function accelerationProgress(status: AccelerationStatus): number | undefined {
  if (status.phase !== "downloading") return undefined;
  const total = status.totalBytes > 0 ? status.totalBytes : status.candidate?.downloadBytes;
  if (!total || !Number.isFinite(total) || !Number.isFinite(status.downloadedBytes)) return undefined;
  return Math.max(0, Math.min(100, status.downloadedBytes / total * 100));
}

export function accelerationBackendLabel(backend: AccelerationBackend): string {
  return {cuda: "CUDA", hip: "HIP", sycl: "SYCL"}[backend];
}

export function accelerationStateLabel(status: AccelerationStatus): string {
  switch (status.phase) {
    case "downloading": return "Downloading components…";
    case "installing": return "Verifying and installing…";
    case "ready": return "Ready";
    case "error": return "Unable to prepare acceleration";
    case "available": return "Available";
    default: return "Unavailable";
  }
}
