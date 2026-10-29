import { describe, expect, it } from "vitest";
import { supportedReasoningEffort } from "./modelReasoning";

describe("model-specific reasoning", () => {
  it("drops the previous model's effort when levels are unavailable", () => {
    for (const levels of [undefined, null, []])
      expect(supportedReasoningEffort(levels, "high")).toBeNull();
  });
  it("only keeps levels declared by the selected model", () => {
    expect(supportedReasoningEffort(["low", "high"], "high")).toBe("high");
    expect(supportedReasoningEffort(["low", "medium"], "high")).toBeNull();
    expect(supportedReasoningEffort(["low", "high"], null)).toBeNull();
  });
});
