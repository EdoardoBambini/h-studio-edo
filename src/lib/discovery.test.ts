import { describe, expect, it } from "vitest";
import {
  LatestRequest,
  mergeRepositories,
  modelFit,
  quantization,
  type FitHardware,
} from "./discovery";
import type { HubModel } from "./types";
const G = 1024 ** 3;
const file = (size: number) => ({ sizeBytes: size * G, isAuxiliary: false });
const desktop: FitHardware = {
  os: "Linux",
  memoryTotalBytes: 64 * G,
  memoryUsedBytes: 12 * G,
  gpu: { memoryTotalBytes: 24 * G, memoryUsedBytes: G },
};
describe("catalog memory guidance", () => {
  it("includes a disclosed context allowance instead of checking file size alone", () => {
    expect(modelFit(file(17), desktop, 32768).tone).toBe("success");
    expect(modelFit(file(17), desktop, 131072).tone).toBe("warning");
    expect(modelFit(file(100), desktop, 32768).tone).toBe("error");
    expect(modelFit(file(17), desktop, 32768).reason).toContain(
      "not a measured KV-cache"
    );
  });
  it("takes current GPU pressure into account without treating RAM fallback as full GPU fit", () => {
    const busy = {
      ...desktop,
      gpu: { memoryTotalBytes: 24 * G, memoryUsedBytes: 23 * G },
    };
    expect(modelFit(file(17), busy, 32768).label).toBe(
      "RAM / offload may be needed"
    );
    expect(modelFit(file(17), desktop, 32768, "0").label).toBe(
      "Likely RAM fit"
    );
  });
  it("never double-counts shared Apple memory", () => {
    const mac = {
      ...desktop,
      os: "Darwin",
      memoryTotalBytes: 16 * G,
      memoryUsedBytes: 4 * G,
    };
    expect(modelFit(file(16), mac, 32768).tone).toBe("error");
    expect(modelFit(file(2), mac, 32768).label).toBe(
      "Likely shared-memory fit"
    );
  });
  it("does not predict standalone fit for draft files or missing information", () => {
    expect(
      modelFit({ ...file(1), isAuxiliary: true }, desktop, 32768).estimatedBytes
    ).toBeNull();
    expect(modelFit(file(1), null, 32768).tone).toBe("neutral");
    expect(
      modelFit({ sizeBytes: null, isAuxiliary: false }, desktop, 32768).tone
    ).toBe("neutral");
    expect(quantization("Qwen3-4B-Q4_K_M.gguf")).toBe("Q4_K_M");
    expect(quantization("Qwen3-4B.gguf")).toBeNull();
  });
});
describe("progressive catalog requests", () => {
  it("invalidates old search and pagination work immediately when the input changes", async () => {
    const latest = new LatestRequest();
    const old = latest.begin();
    const fresh = latest.begin();
    const results: string[] = [];
    await Promise.all([
      Promise.resolve().then(() => {
        if (!fresh.aborted) results.push("new query");
      }),
      Promise.resolve().then(() => {
        if (!old.aborted) results.push("old page");
      }),
    ]);
    expect(results).toEqual(["new query"]);
    latest.cancel();
    expect(fresh.aborted).toBe(true);
  });
  it("preserves result order and deduplicates overlapping pages", () => {
    const model = (id: string) =>
      ({
        id,
        downloads: 0,
        likes: 0,
        tags: [],
        lastModified: null,
      } as HubModel);
    expect(
      mergeRepositories(
        [model("a"), model("b")],
        [model("b"), model("c"), model("c")]
      ).map((m) => m.id)
    ).toEqual(["a", "b", "c"]);
  });
});
