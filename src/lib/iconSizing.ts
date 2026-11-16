export type IconProfile = "compact" | "standard" | "large";

/** Select geometry by CSS viewport, independently of the display's pixel ratio. */
export function iconProfileForSize(size: number): IconProfile {
  return size <= 16 ? "compact" : size <= 20 ? "standard" : "large";
}

const listeners = new Map<SVGSVGElement, (width: number) => void>();
let observer: ResizeObserver | undefined;

/** One observer for every mounted icon; no scroll listeners or per-frame reads. */
export function observeIconSize(element: SVGSVGElement, update: (profile: IconProfile) => void) {
  let profile: IconProfile | undefined;
  const measure = (width: number) => {
    // Collapsed/hidden containers must not reset a previously measured icon.
    if (!Number.isFinite(width) || width <= 0) return;
    const next = iconProfileForSize(width);
    if (next !== profile) { profile = next; update(next); }
  };
  const listener = () => measure(parseFloat(getComputedStyle(element).width));
  listeners.set(element, measure);
  // Read before the first paint so a 24px rail icon starts with its own geometry.
  listener();
  if (typeof ResizeObserver !== "undefined") {
    observer ??= new ResizeObserver(entries => {
      for (const entry of entries) listeners.get(entry.target as SVGSVGElement)?.(entry.contentRect.width);
    });
    observer.observe(element);
  }
  return () => {
    listeners.delete(element);
    observer?.unobserve(element);
    if (!listeners.size) { observer?.disconnect(); observer = undefined; }
  };
}
