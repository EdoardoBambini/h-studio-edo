import type { DownloadJob } from "./types";
import type { AppTransfer } from "./transfers";
export const isActiveDownload = (state: string) => ["queued", "downloading", "verifying", "installing", "checking", "removing"].includes(state);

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
  if (!models.length || models.some(job => !(typeof job.totalBytes === "number" && Number.isFinite(job.totalBytes) && job.totalBytes > 0 && Number.isFinite(job.downloadedBytes)))) return null;
  const total = models.reduce((sum, job) => sum + job.totalBytes!, 0);
  const received = models.reduce((sum, job) => sum + Math.min(job.totalBytes!, Math.max(0, job.downloadedBytes)), 0);
  return Math.min(100, Math.max(0, 100 * received / total));
}
