import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  // Keep Rust errors on screen, and use the port tauri.conf.json expects.
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: {
    target: "safari16",
    rolldownOptions: { input: ["index.html", "overlay.html", "meeting.html", "meetings.html"] },
  },
});
