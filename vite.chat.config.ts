import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  base: "/chat/",
  plugins: [react(), {
    name: "remote-chat-index",
    enforce: "post",
    generateBundle(_options, bundle) {
      const page = bundle["chat.html"];
      if (page) { page.fileName = "index.html"; bundle["index.html"] = page; delete bundle["chat.html"]; }
    },
  }],
  build: {outDir: "dist-chat", emptyOutDir: true, rollupOptions: {input: "chat.html"}},
});
