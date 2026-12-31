import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    // tauri.conf.jsonのdevUrlと合わせる。
    host: "127.0.0.1",
    port: 45120,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  test: { environment: "happy-dom" },
});
