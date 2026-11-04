import { useSyncExternalStore } from "react";
export interface AppTransfer {
  id: string;
  label: string;
  kind: "plugin" | "skill";
  state: "downloading" | "installing" | "checking" | "completed" | "failed";
  message?: string;
  progress?: number;
}
let transfers: AppTransfer[] = [];
const listeners = new Set<() => void>();
export function recordAppTransfer(item: AppTransfer) {
  transfers = [
    ...transfers.filter((existing) => existing.id !== item.id),
    item,
  ].slice(-40);
  for (const listener of listeners) listener();
}
/** Terminal installs have already committed or rolled back native staging. */
export function removeAppTransfer(id: string) {
  const item = transfers.find(item => item.id === id);
  if (!item || !["completed", "failed"].includes(item.state)) return false;
  transfers = transfers.filter(item => item.id !== id);
  for (const listener of listeners) listener();
  return true;
}
export function getAppTransfers() {
  return transfers;
}
export function useAppTransfers() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getAppTransfers,
    getAppTransfers,
  );
}

/** Record before publishing so a newly mounted panel cannot miss the operation. */
export function publishAppTransfer(item: AppTransfer) {
  recordAppTransfer(item);
  window.dispatchEvent(new CustomEvent<AppTransfer>("hstudio-transfer", {detail: item}));
}
