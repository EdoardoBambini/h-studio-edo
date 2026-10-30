import { useLayoutEffect, useState, type RefObject } from "react";

type Rect = { top: number; bottom: number; left: number; width: number };
type Viewport = { top: number; left: number; width: number; height: number };
export type OverlaySide = "top" | "bottom" | "left" | "right";
export function overlayPosition(
  anchor: Rect,
  size: { width: number; height: number },
  viewport: Viewport,
  preferred: OverlaySide = "top",
  align: "start" | "center" = "center",
) {
  const edge = 12;
  const gap = 8;
  const viewportRight = viewport.left + viewport.width;
  const viewportBottom = viewport.top + viewport.height;
  const visible =
    anchor.bottom > viewport.top &&
    anchor.top < viewportBottom &&
    anchor.left + anchor.width > viewport.left &&
    anchor.left < viewportRight;
  if (preferred === "left" || preferred === "right") {
    const leftSpace = Math.max(0, anchor.left - viewport.left - edge - gap);
    const rightSpace = Math.max(
      0,
      viewportRight - anchor.left - anchor.width - edge - gap,
    );
    const preferredSpace = preferred === "left" ? leftSpace : rightSpace;
    const side = size.width <= preferredSpace
      ? preferred
      : leftSpace > rightSpace ? "left" : "right";
    const maxWidth = Math.min(
      Math.max(0, viewport.width - edge * 2),
      side === "left" ? leftSpace : rightSpace,
    );
    const maxHeight = Math.max(0, viewport.height - edge * 2);
    const width = Math.min(size.width, maxWidth);
    const height = Math.min(size.height, maxHeight);
    const idealTop = align === "start"
      ? anchor.top
      : anchor.top + (anchor.bottom - anchor.top - height) / 2;
    return {
      top: Math.min(
        Math.max(viewport.top + edge, idealTop),
        Math.max(viewport.top + edge, viewportBottom - edge - height),
      ),
      left: Math.min(
        Math.max(viewport.left + edge,
          side === "left" ? anchor.left - gap - width : anchor.left + anchor.width + gap),
        Math.max(viewport.left + edge, viewportRight - edge - width),
      ),
      maxHeight,
      maxWidth,
      side,
      visible,
    };
  }
  const topSpace = Math.max(0, anchor.top - viewport.top - edge - gap);
  const bottomSpace = Math.max(
    0,
    viewport.top + viewport.height - anchor.bottom - edge - gap,
  );
  const fitsPreferred =
    size.height <= (preferred === "top" ? topSpace : bottomSpace);
  const side = fitsPreferred
    ? preferred
    : topSpace > bottomSpace
      ? "top"
      : "bottom";
  const maxHeight = side === "top" ? topSpace : bottomSpace;
  const height = Math.min(size.height, maxHeight);
  const width = Math.min(size.width, Math.max(0, viewport.width - edge * 2));
  const idealLeft =
    align === "start" ? anchor.left : anchor.left + (anchor.width - width) / 2;
  return {
    top: side === "top" ? anchor.top - gap - height : anchor.bottom + gap,
    left: Math.min(
      Math.max(viewport.left + edge, idealLeft),
      viewport.left + viewport.width - width - edge,
    ),
    maxHeight,
    maxWidth: undefined,
    side,
    visible,
  };
}
export function useOverlayPosition(
  anchor: RefObject<HTMLElement | null>,
  overlay: RefObject<HTMLElement | null>,
  open: boolean,
  preferred: OverlaySide = "top",
  align: "start" | "center" = "center",
  matchWidth = false,
  contentKey?: string,
  minAnchorWidth = false,
  heightLimit?: number,
) {
  const [position, setPosition] = useState<
    ReturnType<typeof overlayPosition> & { width?: number; minWidth?: number }
  >();
  useLayoutEffect(() => {
    if (!open) {
      setPosition(undefined);
      return;
    }
    const target = anchor.current;
    const floating = overlay.current;
    if (!target || !floating) return;
    let frame = 0;
    const update = () => {
      const rect = target.getBoundingClientRect();
      const visual = window.visualViewport;
      const viewport = {
        left: visual?.offsetLeft || 0,
        top: visual?.offsetTop || 0,
        width: visual?.width || document.documentElement.clientWidth,
        height: visual?.height || window.innerHeight,
      };
      const minWidth = minAnchorWidth
        ? Math.min(rect.width, Math.max(0, viewport.width - 24))
        : undefined;
      const width = matchWidth
        ? Math.min(rect.width, viewport.width - 24)
        : Math.min(
            Math.max(
              floating.scrollWidth + floating.offsetWidth - floating.clientWidth,
              minWidth ?? 0,
            ),
            viewport.width - 24,
          );
      const next = overlayPosition(
        rect,
        {
          width,
          height: Math.min(
            floating.scrollHeight +
              floating.offsetHeight -
              floating.clientHeight,
            heightLimit ?? (matchWidth ? 320 : viewport.height - 24),
          ),
        },
        viewport,
        preferred,
        align,
      );
      setPosition((current) => {
        const value = { ...next, width: matchWidth ? width : undefined, minWidth };
        return JSON.stringify(current) === JSON.stringify(value)
          ? current
          : value;
      });
    };
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(update);
    };
    update();
    const observer = new ResizeObserver(schedule);
    observer.observe(target);
    observer.observe(floating);
    for (let parent = target.parentElement; parent; parent = parent.parentElement) {
      if (parent.matches(".disclosure,.modal,.modal-body")) observer.observe(parent);
    }
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    window.visualViewport?.addEventListener("resize", schedule);
    window.visualViewport?.addEventListener("scroll", schedule);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      window.visualViewport?.removeEventListener("resize", schedule);
      window.visualViewport?.removeEventListener("scroll", schedule);
    };
  }, [anchor, overlay, open, preferred, align, matchWidth, contentKey, minAnchorWidth, heightLimit]);
  return position;
}
