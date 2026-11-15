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
  currentMaxScroll = metrics.maxScroll,
): number {
  const travel = metrics.trackLength - metrics.thumbLength;
  if (travel <= 0 || metrics.maxScroll <= 0 || currentMaxScroll <= 0) return 0;
  // Keep the grab's proportional position, but use the current content extent.
  // A streaming response can grow after pointer-down; its old max is no longer
  // the end, even when the thumb has travelled to the bottom of its track.
  const fraction = startOffset / metrics.maxScroll + pointerDelta / travel;
  return Math.max(0, Math.min(1, fraction)) * currentMaxScroll;
}
