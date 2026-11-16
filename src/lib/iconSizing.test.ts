import {afterEach, expect, it, vi} from "vitest";
import {iconProfileForSize, observeIconSize} from "./iconSizing";
import {materialGlyphProfiles, materialIconNames, materialSelectedIconNames} from "../materialSymbols";

afterEach(() => vi.unstubAllGlobals());

it("uses the compact geometry for micro icons and the dedicated profiles for 20/24px", () => {
  for (const size of [11, 12, 14, 16]) expect(iconProfileForSize(size)).toBe("compact");
  expect(iconProfileForSize(20)).toBe("standard");
  for (const size of [24, 36, 42]) expect(iconProfileForSize(size)).toBe("large");
  for (const profile of Object.values(materialGlyphProfiles)) {
    for (const name of [...Object.values(materialIconNames), ...Object.values(materialSelectedIconNames)]) {
      expect(profile[name].paths.length).toBeGreaterThan(0);
      expect(profile[name].viewBox.split(/\s+/)).toHaveLength(4);
    }
  }
});

it("shares observation, ignores hidden/same-size notifications, and releases detached icons", () => {
  let notify!: ResizeObserverCallback;
  const observe = vi.fn(), unobserve = vi.fn(), disconnect = vi.fn();
  const construct = vi.fn();
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: ResizeObserverCallback) { notify = callback; construct(); }
    observe = observe; unobserve = unobserve; disconnect = disconnect;
  });
  vi.stubGlobal("getComputedStyle", (element: {width: number}) => ({width: `${element.width}px`}));
  const first = {width: 24} as unknown as SVGSVGElement;
  const second = {width: 16} as unknown as SVGSVGElement;
  const a = vi.fn(), b = vi.fn();
  const detachA = observeIconSize(first, a), detachB = observeIconSize(second, b);
  try {
    expect(construct).toHaveBeenCalledOnce();
    expect(a).toHaveBeenLastCalledWith("large");
    expect(b).toHaveBeenLastCalledWith("compact");
    const resize = (element: SVGSVGElement, width: number) => notify([
      {target: element, contentRect: {width}} as unknown as ResizeObserverEntry,
    ], {} as ResizeObserver);
    resize(first, 24); resize(first, 0); resize(first, NaN);
    expect(a).toHaveBeenCalledTimes(1);
    resize(first, 20);
    expect(a).toHaveBeenLastCalledWith("standard");
    detachA(); resize(first, 16);
    expect(a).toHaveBeenCalledTimes(2);
    expect(disconnect).not.toHaveBeenCalled();
  } finally { detachB(); }
  expect(unobserve).toHaveBeenCalledTimes(2);
  expect(disconnect).toHaveBeenCalledOnce();
});

it("can render the initial profile without ResizeObserver", () => {
  vi.stubGlobal("ResizeObserver", undefined);
  vi.stubGlobal("getComputedStyle", () => ({width: "20px"}));
  const update = vi.fn();
  const detach = observeIconSize({} as SVGSVGElement, update);
  expect(update).toHaveBeenCalledExactlyOnceWith("standard");
  detach();
});
