import { describe, expect, it } from "vitest";
import { automaticReadDelay, canRetryRead } from "./useAutomaticReadRetry";

describe("automatic metadata recovery", () => {
  it("backs off and caps retries", () => {
    expect([0, 1, 2, 3, 4, 20].map(automaticReadDelay)).toEqual([5000, 10000, 20000, 40000, 60000, 60000]);
  });
  it("does not repeatedly retry a configuration or access error", () => {
    for (const error of ["HTTP 401", "HTTP 422", "Permission denied", "Unsupported repository", "File not found"]) expect(canRetryRead(error)).toBe(false);
    for (const error of ["HTTP 502", "Network timeout", "Marketplace host could not be resolved", "Connection unavailable"]) expect(canRetryRead(error)).toBe(true);
  });
});
