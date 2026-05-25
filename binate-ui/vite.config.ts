/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1421,
    strictPort: true,
    // Don't watch the Rust build output — src-tauri/target has thousands of
    // files and exhausts the inotify watch limit (ENOSPC), crashing the dev
    // server. Matches Tauri's default vite template.
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "esnext",
    minify: !process.env.TAURI_DEBUG ? "esbuild" : false,
    sourcemap: !!process.env.TAURI_DEBUG,
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/__tests__/setup.ts"],
    // Some event-driven component tests (e.g. ModbusClientPanel) are flaky under
    // the parallel CI load on the many-core runner: an async findBy can exceed
    // its timeout before the mocked Tauri event lands. Retry rides over the
    // load-induced flake without masking a genuinely broken test (which fails
    // every attempt). Proper fix is to make those tests await event delivery
    // deterministically rather than rely on the default findBy timeout.
    retry: 2,
  },
});
