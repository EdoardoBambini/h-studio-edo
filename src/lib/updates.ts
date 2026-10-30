import { invoke } from "@tauri-apps/api/core";

export type AppUpdateStatus = {
  enabled: boolean;
  packaged: boolean;
  repository: string | null;
  hasCredential: boolean;
  phase: "" | "idle" | "available" | "downloading" | "ready" | "installing" | "error";
  version: string | null;
  notes: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  error: string | null;
};

export const appUpdates = {
  status: () => invoke<AppUpdateStatus>("app_update_status"),
  check: () => invoke<AppUpdateStatus>("check_app_update"),
  download: () => invoke<AppUpdateStatus>("download_app_update"),
  install: () => invoke<AppUpdateStatus>("install_app_update"),
  setCredential: (token: string | null) => invoke<AppUpdateStatus>("set_app_update_credential", {token}),
};

export function publishUpdateStatus(status: AppUpdateStatus) {
  window.dispatchEvent(new CustomEvent<AppUpdateStatus>("app-updates-changed", {detail: status}));
}

export function updateProgress(status: AppUpdateStatus): number | undefined {
  if (!status.totalBytes || status.totalBytes <= 0) return undefined;
  return Math.min(100, Math.max(0, status.downloadedBytes / status.totalBytes * 100));
}
