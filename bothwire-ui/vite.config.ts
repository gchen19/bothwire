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
    // The oldest engine the packages claim to run on: Safari 15.4, the system
    // WebKit of macOS 12.3 (bundle.macOS.minimumSystemVersion in
    // tauri.conf.json). Move the two together (gh #366).
    target: "safari15.4",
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
    // On the slow self-hosted Windows runner (windows-runner), spawning the default
    // multi-worker pool can exceed vitest's ~60s worker-start budget ("Timeout
    // waiting for worker to respond", not configurable). Setting
    // VITEST_SINGLE_FORK (the Windows CI step does) disables file parallelism so
    // all test files run sequentially in a single forked worker — no many-worker
    // RPC contention — which boots well inside the budget. Linux CI leaves this
    // unset and keeps the fast parallel pool. (#150)
    // NB: `poolOptions.forks.singleFork` was removed in Vitest 4; `fileParallelism`
    // is the supported knob (see the v4 pool-rework migration guide).
    ...(process.env.VITEST_SINGLE_FORK
      ? { pool: "forks" as const, fileParallelism: false }
      : {}),
  },
});
