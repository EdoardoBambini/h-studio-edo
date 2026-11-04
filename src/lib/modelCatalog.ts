import type { DownloadJob, ScannedModel } from "./types";
export function modelCatalogAvailability(
  hash: unknown,
  models: ScannedModel[],
  downloads: DownloadJob[],
) {
  const sha = typeof hash === "string" ? hash.toLowerCase() : "";
  if (
    sha &&
    models.some((model) => model.downloadSha256?.toLowerCase() === sha)
  )
    return {
      blocked: true,
      label: "Downloaded",
      reason: "This model is already available on this computer.",
    };
  if (
    sha &&
    downloads.some(
      (job) =>
        job.sha256?.toLowerCase() === sha &&
        ["queued", "downloading", "verifying"].includes(job.state),
    )
  )
    return {
      blocked: true,
      label: "Downloading",
      reason:
        "This model is already downloading. Open Downloads to view its progress.",
    };
  return { blocked: false, label: "Download model", reason: undefined };
}
