import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { desktopPlatform, WindowControls } from "./DesktopChrome";

describe("desktop window chrome", () => {
  it("uses native macOS traffic lights and provides window actions on Linux and Windows", () => {
    for (const platform of ["linux", "windows"] as const) {
      const html = renderToStaticMarkup(
        createElement(WindowControls, {
          native: true,
          platform,
          onError: () => {},
        })
      );
      for (const label of [
        "Minimize window",
        "Maximize window",
        "Close window",
      ])
        expect(html).toContain(label);
    }
    for (const [native, platform] of [
      [true, "mac"],
      [false, "linux"],
    ] as const)
      expect(
        renderToStaticMarkup(
          createElement(WindowControls, { native, platform, onError: () => {} })
        )
      ).toBe("");
  });
  it("identifies the desktop platform without using the provider's operating system", () => {
    expect(
      desktopPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")
    ).toBe("mac");
    expect(desktopPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe(
      "windows"
    );
    expect(desktopPlatform("Mozilla/5.0 (X11; Linux x86_64)")).toBe("linux");
  });
});
