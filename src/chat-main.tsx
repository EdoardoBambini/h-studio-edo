import React from "react";
import ReactDOM from "react-dom/client";
import { enableRemoteChatTransport } from "./lib/remoteChatTransport";
import RemoteChat from "./RemoteChat";
import { initializeTheme } from "./lib/theme";
import { initializeFieldCaptions } from "./lib/fieldCaptions";
import { initializeTextSelection } from "./lib/textSelection";
import { preventFileDropNavigation } from "./lib/fileDrop";

initializeTheme();
initializeFieldCaptions();
initializeTextSelection();
enableRemoteChatTransport();
preventFileDropNavigation();
ReactDOM.createRoot(document.getElementById("root")!).render(<React.StrictMode><RemoteChat/></React.StrictMode>);
