import { describe, expect, it, vi } from "vitest";
import { updateProgress, type AppUpdateStatus } from "./updates";

describe("native update progress", () => {
  const status = { downloadedBytes: 500, totalBytes: 1000 } as AppUpdateStatus;
  it("shows measured bytes without inventing a total", () => {
    expect(updateProgress(status)).toBe(50);
    expect(updateProgress({...status, totalBytes: null})).toBeUndefined();
    expect(updateProgress({...status, totalBytes: 0})).toBeUndefined();
  });
  it("stays within progressbar bounds", () => {
    expect(updateProgress({...status, downloadedBytes: 1500})).toBe(100);
  });
});


describe("shared background update checks", () => {
  it("coalesces Settings and rail requests and reuses the interval without downloading", async () => {
    const {appUpdates, checkAppUpdateAutomatically} = await import("./updates");
    const status = {enabled:true, packaged:true, repository:null, phase:"idle" as const, version:null, notes:null, downloadedBytes:0,totalBytes:null,error:null};
    const check = vi.spyOn(appUpdates, "check").mockResolvedValue(status);
    const cached = vi.spyOn(appUpdates, "status").mockResolvedValue(status);
    const download = vi.spyOn(appUpdates, "download");
    await Promise.all([checkAppUpdateAutomatically(), checkAppUpdateAutomatically()]);
    expect(check).toHaveBeenCalledTimes(1);
    await checkAppUpdateAutomatically();
    expect(check).toHaveBeenCalledTimes(1);expect(cached).toHaveBeenCalledTimes(1);expect(download).not.toHaveBeenCalled();
    vi.restoreAllMocks();
  });
});
