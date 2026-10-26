import { describe, expect, it } from "vitest";
import { overlayPosition } from "./overlays";
const viewport = { top: 0, left: 0, width: 500, height: 600 };
describe("floating overlay placement", () => {
  it("flips below a trigger at the top edge", () => {
    const result = overlayPosition(
      { top: 4, bottom: 30, left: 100, width: 40 },
      { width: 200, height: 70 },
      viewport,
    );
    expect(result.side).toBe("bottom");
    expect(result.top).toBe(38);
  });
  it("flips above a trigger at the bottom edge", () => {
    const result = overlayPosition(
      { top: 565, bottom: 595, left: 100, width: 40 },
      { width: 200, height: 70 },
      viewport,
      "bottom",
    );
    expect(result.side).toBe("top");
    expect(result.top).toBe(487);
  });
  it("shifts left or right to stay inside viewport gutters", () => {
    for (const left of [-10, 475]) {
      const result = overlayPosition(
        { top: 250, bottom: 280, left, width: 40 },
        { width: 280, height: 70 },
        viewport,
      );
      expect(result.left).toBeGreaterThanOrEqual(12);
      expect(result.left + 280).toBeLessThanOrEqual(488);
    }
  });
  it("uses the larger side and limits height when neither side fits", () => {
    const result = overlayPosition(
      { top: 320, bottom: 350, left: 10, width: 100 },
      { width: 300, height: 1000 },
      viewport,
      "bottom",
    );
    expect(result.side).toBe("top");
    expect(result.maxHeight).toBe(300);
    expect(result.top).toBe(12);
  });
  it("accounts for a shifted visual viewport and hides offscreen anchors", () => {
    const result = overlayPosition(
      { top: -100, bottom: -70, left: 5, width: 40 },
      { width: 200, height: 50 },
      { ...viewport, left: 20, top: 10 },
    );
    expect(result.left).toBe(32);
    expect(result.visible).toBe(false);
  });
});
