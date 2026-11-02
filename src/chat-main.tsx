import React from "react";
import ReactDOM from "react-dom/client";
import { enableRemoteChatTransport } from "./lib/remoteChatTransport";
import RemoteChat from "./RemoteChat";
import { initializeTheme } from "./lib/theme";

initializeTheme();
enableRemoteChatTransport();
ReactDOM.createRoot(document.getElementById("root")!).render(<React.StrictMode><RemoteChat/></React.StrictMode>);
