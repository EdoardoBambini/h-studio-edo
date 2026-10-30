import { describe, expect, it } from "vitest";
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
