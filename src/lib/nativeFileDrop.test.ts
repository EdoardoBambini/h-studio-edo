import {describe, expect, it} from "vitest";
import {nativeDropPlatform, nativeFileDropInside, nativeFileDropPoint} from "./nativeFileDrop";

const bounds = {left: 304, top: 48, right: 1360, bottom: 900};
const css = {width: 1360, height: 900};
const retina = {physicalWidth: 2720, physicalHeight: 1800, scaleFactor: 2};
describe("native file drop geometry", () => {
  it.each(["mac", "linux"] as const)("keeps the complete left edge on %s HiDPI displays", platform => {
    for (const point of [{x: 305, y: 49}, {x: 800, y: 450}, {x: 1359, y: 899}]) {
      const result = nativeFileDropPoint(point, platform, css, retina, 2);
      expect(result).toEqual(point); expect(nativeFileDropInside(result, bounds)).toBe(true);
    }
    expect(nativeFileDropInside(nativeFileDropPoint({x: 303, y: 450}, platform, css, retina, 2), bounds)).toBe(false);
  });
  it("converts Win32 physical coordinates at fractional and whole monitor densities", () => {
    for (const scale of [1, 1.25, 1.5, 2]) {
      const viewport = {physicalWidth: css.width * scale, physicalHeight: css.height * scale, scaleFactor: scale};
      const result = nativeFileDropPoint({x: 320 * scale, y: 100 * scale}, "windows", css, viewport, scale);
      expect(result).toEqual({x: 320, y: 100}); expect(nativeFileDropInside(result, bounds)).toBe(true);
    }
  });
  it.each(["mac", "linux", "windows"] as const)("handles %s webview zoom without confusing it with screen density", platform => {
    const zoomed = {width: css.width / 1.25, height: css.height / 1.25};
    const native = platform === "windows" ? {x: 800, y: 250} : {x: 400, y: 125};
    expect(nativeFileDropPoint(native, platform, zoomed, retina, 2)).toEqual({x: 320, y: 100});
  });
  it("uses a platform-correct fallback until native viewport metrics arrive", () => {
    expect(nativeFileDropPoint({x: 320, y: 100}, "mac", css, null, 2)).toEqual({x: 320, y: 100});
    expect(nativeFileDropPoint({x: 320, y: 100}, "linux", css, null, 2)).toEqual({x: 320, y: 100});
    expect(nativeFileDropPoint({x: 640, y: 200}, "windows", css, null, 2)).toEqual({x: 320, y: 100});
    expect(nativeFileDropPoint({x: 320, y: 100}, "mac", css, {...retina,scaleFactor:NaN}, 0)).toEqual({x: 320, y: 100});
    expect(nativeFileDropInside({x:NaN,y:50},bounds)).toBe(false);
    expect(nativeFileDropInside({x:320,y:50},undefined)).toBe(false);
  });
  it("recognizes desktop platforms without a native call in the drag path", () => {
    expect(nativeDropPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")).toBe("mac");
    expect(nativeDropPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe("windows");
    expect(nativeDropPlatform("Mozilla/5.0 (X11; Linux x86_64)")).toBe("linux");
  });
});
