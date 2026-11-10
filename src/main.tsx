import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initializeTheme } from "./lib/theme";
import { initializeDesktopContextMenu } from "./lib/desktopContextMenu";
import { initializeFieldCaptions } from "./lib/fieldCaptions";
import { initializeTextSelection } from "./lib/textSelection";
import { preventFileDropNavigation } from "./lib/fileDrop";
initializeTheme();
initializeDesktopContextMenu();
initializeFieldCaptions();
initializeTextSelection();
preventFileDropNavigation();
ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
