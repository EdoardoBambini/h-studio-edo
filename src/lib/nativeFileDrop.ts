export type NativeDropPlatform = "mac" | "windows" | "linux";
export interface NativeDropViewport {
  physicalWidth: number;
  physicalHeight: number;
  scaleFactor: number;
}
interface Point {x: number; y: number}
interface Viewport {width: number; height: number}
interface Bounds {left: number; right: number; top: number; bottom: number}
const positive = (value: number) => Number.isFinite(value) && value > 0;

export function nativeDropPlatform(userAgent: string): NativeDropPlatform {
  return /Macintosh|Mac OS X/.test(userAgent) ? "mac" : /Windows/.test(userAgent) ? "windows" : "linux";
}

/** Wry 0.57 emits AppKit/GDK logical points, but Win32 client physical pixels.
 * Tauri currently labels all three as PhysicalPosition without converting.
 * Comparing native viewport size with the DOM viewport also handles webview
 * zoom independently from monitor density; devicePixelRatio alone cannot.
 */
export function nativeFileDropPoint(position: Point, platform: NativeDropPlatform, css: Viewport,
  viewport: NativeDropViewport | null, devicePixelRatio = 1): Point {
  if (viewport && positive(viewport.physicalWidth) && positive(viewport.physicalHeight)
    && positive(viewport.scaleFactor) && positive(css.width) && positive(css.height)) {
    const unitsPerPhysicalPixel = platform === "windows" ? 1 : 1 / viewport.scaleFactor;
    return {
      x: position.x * css.width / (viewport.physicalWidth * unitsPerPhysicalPixel),
      y: position.y * css.height / (viewport.physicalHeight * unitsPerPhysicalPixel),
    };
  }
  const fallback = platform === "windows" && positive(devicePixelRatio) ? devicePixelRatio : 1;
  return {x: position.x / fallback, y: position.y / fallback};
}

export function nativeFileDropInside(position: Point, bounds: Bounds | undefined) {
  return !!bounds && Number.isFinite(position.x) && Number.isFinite(position.y)
    && position.x >= bounds.left && position.x <= bounds.right
    && position.y >= bounds.top && position.y <= bounds.bottom;
}
