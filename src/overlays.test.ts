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
  it("places a rail tooltip to the right and centers it vertically", () => {
    const result = overlayPosition(
      { top: 240, bottom: 280, left: 16, width: 40 },
      { width: 140, height: 60 }, viewport, "right",
    );
    expect(result.side).toBe("right");
    expect(result.left).toBe(64);
    expect(result.top).toBe(230);
    expect(result.visible).toBe(true);
  });
  it("flips a right tooltip left near the right edge and vice versa", () => {
    const right = overlayPosition(
      { top: 240, bottom: 280, left: 445, width: 40 },
      { width: 140, height: 60 }, viewport, "right",
    );
    expect(right.side).toBe("left");
    expect(right.left).toBe(297);
    const left = overlayPosition(
      { top: 240, bottom: 280, left: 16, width: 40 },
      { width: 140, height: 60 }, viewport, "left",
    );
    expect(left.side).toBe("right");
    expect(left.left).toBe(64);
  });
  it("keeps horizontal tooltips inside top and bottom viewport gutters", () => {
    for (const top of [0, 570]) {
      const result = overlayPosition(
        { top, bottom: top + 30, left: 16, width: 40 },
        { width: 140, height: 100 }, viewport, "right",
      );
      expect(result.top).toBeGreaterThanOrEqual(12);
      expect(result.top + 100).toBeLessThanOrEqual(588);
      expect(result.side).toBe("right");
    }
  });
  it("bounds horizontal tooltip dimensions when neither side fits", () => {
    const result = overlayPosition(
      { top: 280, bottom: 320, left: 230, width: 40 },
      { width: 400, height: 1000 }, viewport, "right",
    );
    expect(result.maxWidth).toBe(210);
    expect(result.maxHeight).toBe(576);
    expect(result.top).toBe(12);
    expect(result.left + result.maxWidth!).toBeLessThanOrEqual(488);
  });
  it("accounts for shifted visual viewports on either horizontal side", () => {
    const result = overlayPosition(
      { top: 10, bottom: 40, left: 450, width: 40 },
      { width: 140, height: 100 }, { ...viewport, left: 20, top: 10 }, "right",
    );
    expect(result.side).toBe("left");
    expect(result.top).toBe(22);
    expect(result.left).toBe(302);
  });
  it("hides horizontally offscreen anchors too, on every preferred side", () => {
    for (const preferred of ["top", "bottom", "left", "right"] as const) {
      for (const left of [-100, 550]) {
        const result = overlayPosition(
          { top: 250, bottom: 280, left, width: 40 },
          { width: 140, height: 60 }, viewport, preferred,
        );
        expect(result.visible).toBe(false);
      }
    }
  });
});
