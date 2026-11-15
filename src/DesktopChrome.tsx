import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { invoke } from "@tauri-apps/api/core";
import type { ThemePreference, ResolvedTheme } from "./lib/theme";
import { Icon } from "./icons";
import { Tooltip } from "./ui";
import { createPortal } from "react-dom";
import { CapturedScrollbars } from "./CapturedScrollbars";
import "./window-surface.css";

export function desktopPlatform(
  userAgent: string,
): "mac" | "windows" | "linux" {
  if (/Macintosh|Mac OS X/.test(userAgent)) return "mac";
  return /Windows/.test(userAgent) ? "windows" : "linux";
}

const RESIZE_EDGES = [
  "North",
  "NorthEast",
  "East",
  "SouthEast",
  "South",
  "SouthWest",
  "West",
  "NorthWest",
] as const;

/** AppKit's button frames differ with the SDK that built the app. Align the
 * native controls to the measured toolbar instead of assuming that inset. */
async function alignMacWindowControls() {
  const height = document.querySelector(".topbar")?.getBoundingClientRect().height;
  if (height) await invoke("align_window_controls", {titlebarHeight: height});
}

/** Window chrome follows the actual desktop state, rather than viewport size. */
export function DesktopSurface({
  native,
  platform,
  theme,
  resolvedTheme,
}: {
  native: boolean;
  platform: "mac" | "windows" | "linux";
  theme?: ThemePreference;
  resolvedTheme: ResolvedTheme;
}) {
  const [expanded, setExpanded] = useState(false);
  const appearanceWork = useRef(Promise.resolve());
  useEffect(() => {
    if (!native || !theme) return;
    let current = true;
    appearanceWork.current = appearanceWork.current.catch(() => {}).then(async () => {
      if (!current) return;
      const window = getCurrentWebviewWindow();
      await window.setTheme(theme === "system" ? null : theme);
      if (!current || platform === "linux") return;
      const background = getComputedStyle(document.documentElement).getPropertyValue("--sidebar").trim();
      await window.setBackgroundColor(background || (resolvedTheme === "light" ? "#eeeeee" : "#151515"));
      if (current && platform === "mac") await alignMacWindowControls();
    }).catch(error => console.warn("Could not synchronize native appearance", error));
    return () => { current = false; };
  }, [native, platform, theme, resolvedTheme]);
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.desktopSurface = native ? platform : "browser";
    root.dataset.windowExpanded = "false";
    root.dataset.windowFocused = "true";
    if (!native)
      return () => {
        delete root.dataset.desktopSurface;
        delete root.dataset.windowExpanded;
        delete root.dataset.windowFocused;
      };
    let disposed = false;
    const current = getCurrentWindow();
    const refresh = async () => {
      const values = await Promise.allSettled([
        current.isMaximized(),
        current.isFullscreen(),
      ]);
      if (disposed) return;
      const value = values.some(
        (result) => result.status === "fulfilled" && result.value,
      );
      root.dataset.windowExpanded = String(value);
      setExpanded(value);
      if (platform === "mac") await alignMacWindowControls().catch(error => console.warn("Could not align native window controls", error));
    };
    void refresh();
    const resized = current.onResized(() => void refresh());
    const focused = current.onFocusChanged(({ payload }) => {
      root.dataset.windowFocused = String(payload);
      // Some window managers emit a focus event after the fullscreen transition.
      void refresh();
    });
    const topbar = document.querySelector(".topbar");
    const toolbarResized = platform === "mac" && topbar ? new ResizeObserver(() => void refresh()) : null;
    if (topbar) toolbarResized?.observe(topbar);
    return () => {
      disposed = true;
      toolbarResized?.disconnect();
      void resized.then((unlisten) => unlisten()).catch(() => {});
      void focused.then((unlisten) => unlisten()).catch(() => {});
      delete root.dataset.desktopSurface;
      delete root.dataset.windowExpanded;
      delete root.dataset.windowFocused;
    };
  }, [native, platform]);
  return (
    <>
      <CapturedScrollbars />
      {typeof document !== "undefined" &&
        createPortal(
          <>
            <div className="desktop-surface-border" aria-hidden="true" />
            {native && platform === "linux" && !expanded && (
              <div className="desktop-resize-edges" aria-hidden="true">
                {RESIZE_EDGES.map((edge) => (
                  <div
                    key={edge}
                    className={`desktop-resize-edge resize-${edge.toLowerCase()}`}
                    onPointerDown={(event) => {
                      if (event.button !== 0) return;
                      event.preventDefault();
                      void getCurrentWindow()
                        .startResizeDragging(edge)
                        .catch(() => {});
                    }}
                  />
                ))}
              </div>
            )}
          </>,
          document.body,
        )}
    </>
  );
}

/** macOS keeps its native traffic lights in the transparent titlebar overlay. */
export function WindowControls({
  native,
  platform,
  onError,
}: {
  native: boolean;
  platform: "mac" | "windows" | "linux";
  onError: (message: string) => void;
}) {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!native || platform === "mac") return;
    const current = getCurrentWindow();
    let disposed = false;
    const refresh = () =>
      void current
        .isMaximized()
        .then((value) => {
          if (!disposed) setMaximized(value);
        })
        .catch(() => {});
    refresh();
    const listener = current.onResized(refresh);
    return () => {
      disposed = true;
      void listener.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, platform]);
  if (!native || platform === "mac") return null;
  const action = (operation: "minimize" | "toggleMaximize" | "close") => {
    void getCurrentWindow()
      [operation]()
      .catch((error) => onError(String(error)));
  };
  return (
    <div className="window-controls" role="group" aria-label="Window controls">
      <Tooltip content="Minimize">
        <button
          className="icon-control window-control"
          aria-label="Minimize window"
          onClick={() => action("minimize")}
        >
          <Icon name="minus" />
        </button>
      </Tooltip>
      <Tooltip content={maximized ? "Restore" : "Maximize"}>
        <button
          className="icon-control window-control"
          aria-label={maximized ? "Restore window" : "Maximize window"}
          onClick={() => action("toggleMaximize")}
        >
          <Icon name={maximized ? "restore" : "maximize"} />
        </button>
      </Tooltip>
      <Tooltip content="Close">
        <button
          className="icon-control window-control window-close"
          aria-label="Close window"
          onClick={() => action("close")}
        >
          <Icon name="close" />
        </button>
      </Tooltip>
    </div>
  );
}
