import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initializeTheme } from "./lib/theme";
import { initializeDesktopContextMenu } from "./lib/desktopContextMenu";
initializeTheme();
initializeDesktopContextMenu();
ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
