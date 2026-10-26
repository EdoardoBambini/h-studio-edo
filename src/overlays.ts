import { useLayoutEffect, useState, type RefObject } from "react";

type Rect = { top: number; bottom: number; left: number; width: number };
type Viewport = { top: number; left: number; width: number; height: number };
export function overlayPosition(
  anchor: Rect,
  size: { width: number; height: number },
  viewport: Viewport,
  preferred: "top" | "bottom" = "top",
  align: "start" | "center" = "center",
) {
  const edge = 12;
  const gap = 8;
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
    side,
    visible:
      anchor.bottom > viewport.top &&
      anchor.top < viewport.top + viewport.height,
  };
}
export function useOverlayPosition(
  anchor: RefObject<HTMLElement | null>,
  overlay: RefObject<HTMLElement | null>,
  open: boolean,
  preferred: "top" | "bottom" = "top",
  align: "start" | "center" = "center",
  matchWidth = false,
) {
  const [position, setPosition] = useState<
    ReturnType<typeof overlayPosition> & { width?: number }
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
      const width = matchWidth
        ? Math.min(rect.width, viewport.width - 24)
        : Math.min(
            floating.scrollWidth + floating.offsetWidth - floating.clientWidth,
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
            matchWidth ? 320 : viewport.height - 24,
          ),
        },
        viewport,
        preferred,
        align,
      );
      setPosition((current) => {
        const value = { ...next, width: matchWidth ? width : undefined };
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
  }, [anchor, overlay, open, preferred, align, matchWidth]);
  return position;
}
