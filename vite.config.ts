import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  // Scan the application only, never QA pages or Tauri's generated HTML.
  optimizeDeps: {
    entries: ["index.html"],
    include: ["@tauri-apps/api/event", "react-markdown", "remark-gfm", "rehype-highlight"],
  },
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  envPrefix: ["VITE_", "TAURI_ENV_"],
});
