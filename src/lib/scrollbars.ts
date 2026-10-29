export type ScrollAxis = "vertical" | "horizontal";

export interface ScrollbarMetrics {
  trackLength: number;
  thumbLength: number;
  thumbOffset: number;
  maxScroll: number;
}

/** The thumb represents the visible fraction, with a usable minimum hit target. */
export function scrollbarMetrics(
  trackLength: number,
  viewportLength: number,
  contentLength: number,
  scrollOffset: number,
): ScrollbarMetrics {
  const track = Math.max(0, trackLength);
  const maxScroll = Math.max(0, contentLength - viewportLength);
  const thumbLength = Math.min(
    track,
    Math.max(28, (track * viewportLength) / Math.max(contentLength, 1)),
  );
  const travel = track - thumbLength;
  return {
    trackLength: track,
    thumbLength,
    thumbOffset:
      maxScroll > 0
        ? (Math.min(maxScroll, Math.max(0, scrollOffset)) / maxScroll) * travel
        : 0,
    maxScroll,
  };
}

/** Pointer coordinates remain valid beyond the track or the application window. */
export function draggedScrollOffset(
  startOffset: number,
  pointerDelta: number,
  metrics: ScrollbarMetrics,
): number {
  const travel = metrics.trackLength - metrics.thumbLength;
  if (travel <= 0 || metrics.maxScroll <= 0) return 0;
  return Math.max(
    0,
    Math.min(
      metrics.maxScroll,
      startOffset + (pointerDelta / travel) * metrics.maxScroll,
    ),
  );
}
