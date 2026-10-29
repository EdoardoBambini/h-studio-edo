import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Icon } from "./icons";
import { Tooltip } from "./ui";

export function desktopPlatform(
  userAgent: string
): "mac" | "windows" | "linux" {
  if (/Macintosh|Mac OS X/.test(userAgent)) return "mac";
  return /Windows/.test(userAgent) ? "windows" : "linux";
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
          className="window-control"
          aria-label="Minimize window"
          onClick={() => action("minimize")}
        >
          <Icon name="minus" />
        </button>
      </Tooltip>
      <Tooltip content={maximized ? "Restore" : "Maximize"}>
        <button
          className="window-control"
          aria-label={maximized ? "Restore window" : "Maximize window"}
          onClick={() => action("toggleMaximize")}
        >
          <Icon name={maximized ? "restore" : "maximize"} />
        </button>
      </Tooltip>
      <Tooltip content="Close">
        <button
          className="window-control window-close"
          aria-label="Close window"
          onClick={() => action("close")}
        >
          <Icon name="close" />
        </button>
      </Tooltip>
    </div>
  );
}
