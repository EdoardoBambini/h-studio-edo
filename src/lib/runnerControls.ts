import type { AppSnapshot, SystemServiceStatus } from "./types";

/** Service ownership survives a failed engine or an unavailable control channel. */
export function runnerControlState(
  runner: AppSnapshot["runner"] | null | undefined,
  service: Pick<SystemServiceStatus, "active"> | null | undefined,
) {
  const readyState = ["running", "ready"].includes(runner?.state || "");
  const running = !!((runner?.active ?? readyState) || service?.active);
  return {
    running,
    runnerReady: running && readyState,
    transitioning: ["starting", "loading", "stopping"].includes(runner?.state || ""),
  };
}
