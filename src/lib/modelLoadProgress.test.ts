import {describe, expect, it} from "vitest";
import {loadPercent, modelLoadSuffix} from "./modelLoadProgress";
describe("native loading counter labels", () => {
  it("accepts real zero and completed counters without guessing unknown values", () => {
    expect(loadPercent(0)).toBe(0); expect(loadPercent(100)).toBe(100);
    expect(loadPercent(42.8)).toBe(42);
    for (const value of [undefined, null, -1, 101, NaN, Infinity]) expect(loadPercent(value)).toBeUndefined();
  });
  it("keeps auxiliary counters distinct from the main model", () => {
    expect(modelLoadSuffix(42,"model")).toBe(" 42%");
    expect(modelLoadSuffix(12,"projector")).toBe(" · Vision projector 12%");
    expect(modelLoadSuffix(0,"draft")).toBe(" · Draft model 0%");
    expect(modelLoadSuffix(undefined)).toBe("");
  });
});
