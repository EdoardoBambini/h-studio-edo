import type { DownloadJob } from "./types";
import type { AppTransfer } from "./transfers";
export const isActiveDownload = (state: string) => ["queued", "downloading", "verifying", "installing", "checking", "removing"].includes(state);

export function downloadPhase(job: DownloadJob) {
  if (job.state === "verifying") return job.verification ?? null;
  return job.totalBytes === null ? null : {
    processedBytes: job.downloadedBytes, totalBytes: job.totalBytes, bytesPerSecond: job.bytesPerSecond ?? 0,
  };
}

export function remainingDownloadTime(processed: number, total: number, rate: number): string | null {
  const seconds = (total - processed) / rate;
  if (!(rate > 0 && seconds > 0 && Number.isFinite(seconds))) return null;
  if (seconds < 60) return `~${Math.min(59, Math.ceil(seconds / 5) * 5)}s left`;
  const minutes = Math.ceil(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const duration = [hours && `${hours}h`, minutes % 60 && `${minutes % 60}m`].filter(Boolean).join(" ");
  return `~${duration} left`;
}

/** Unknown work stays indeterminate; unrelated bytes and install percentages aren't mixed. */
export function overallDownloadProgress(downloads: DownloadJob[], transfers: AppTransfer[]): number | null {
  const models = downloads.filter(job => isActiveDownload(job.state));
  const installs = transfers.filter(job => isActiveDownload(job.state));
  // Cleanup progress counts files, not downloaded bytes. Keep its aggregate
  // indeterminate instead of showing the old download as already complete.
  if (models.some(job => job.state === "removing")) return null;
  if (models.length && installs.length) return null;
  if (installs.length) {
    if (installs.some(job => typeof job.progress !== "number" || !Number.isFinite(job.progress))) return null;
    return installs.reduce((sum, job) => sum + Math.min(100, Math.max(0, job.progress!)), 0) / installs.length;
  }
  const verifying = models.some(job => job.state === "verifying");
  if (verifying && models.some(job => job.state !== "verifying")) return null;
  const phases = models.map(downloadPhase);
  if (!phases.length || phases.some(phase => !phase || !Number.isFinite(phase.totalBytes)
    || phase.totalBytes <= 0 || !Number.isFinite(phase.processedBytes))) return null;
  const total = phases.reduce((sum, phase) => sum + phase!.totalBytes, 0);
  const processed = phases.reduce((sum, phase) => sum + Math.min(phase!.totalBytes, Math.max(0, phase!.processedBytes)), 0);
  return 100 * processed / total;
}
