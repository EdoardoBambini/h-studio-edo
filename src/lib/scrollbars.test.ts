import { describe, expect, it } from "vitest";
import { draggedScrollOffset, scrollbarMetrics } from "./scrollbars";

describe("captured scrollbar geometry", () => {
  it("maps content position to thumb travel and preserves a usable minimum", () => {
    expect(scrollbarMetrics(200, 200, 1000, 400)).toEqual({
      trackLength: 200,
      thumbLength: 40,
      thumbOffset: 80,
      maxScroll: 800,
    });
    expect(scrollbarMetrics(200, 200, 10000, 0).thumbLength).toBe(28);
  });

  it("clamps outside-window drags and resumes correctly when the pointer returns", () => {
    const metrics = scrollbarMetrics(200, 200, 1000, 400);
    expect(draggedScrollOffset(400, 1000, metrics)).toBe(800);
    expect(draggedScrollOffset(400, -1000, metrics)).toBe(0);
    expect(draggedScrollOffset(400, 40, metrics)).toBe(600);
    expect(draggedScrollOffset(400, 0, metrics)).toBe(400);
  });

  it("handles collapsed tracks and content that does not overflow", () => {
    for (const metrics of [
      scrollbarMetrics(0, 0, 0, 0),
      scrollbarMetrics(10, 200, 1000, 0),
      scrollbarMetrics(200, 200, 100, 0),
    ]) {
      expect(draggedScrollOffset(0, 200, metrics)).toBe(0);
      expect(Number.isFinite(metrics.thumbOffset)).toBe(true);
    }
  });

  it("reaches the live end when content grows while the thumb is held", () => {
    const metrics = scrollbarMetrics(200, 200, 1000, 400);
    expect(draggedScrollOffset(400, 80, metrics, 1600)).toBe(1600);
    expect(draggedScrollOffset(400, 1000, metrics, 2400)).toBe(2400);
    expect(draggedScrollOffset(400, 0, metrics, 1600)).toBe(800);
    expect(draggedScrollOffset(400, -1000, metrics, 1600)).toBe(0);
  });

  it("adapts to shrinking content and retains the drag's proportional position", () => {
    const metrics = scrollbarMetrics(200, 200, 1000, 400);
    expect(draggedScrollOffset(400, 40, metrics, 400)).toBe(300);
    expect(draggedScrollOffset(400, 80, metrics, 400)).toBe(400);
    expect(draggedScrollOffset(400, 80, metrics, 0)).toBe(0);
  });
});
