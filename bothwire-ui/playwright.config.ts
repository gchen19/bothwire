// Real-browser checks against the browser dev mode (gh #359): `npm run test:browser`.
//
// jsdom has no layout and the WebdriverIO suite needs a full app build, so
// neither says whether a control can be clicked at a given window size. This
// runs the dev-mode frontend (`src/devMocks.ts`, no Rust) in headless Chromium.
import { defineConfig } from "@playwright/test";

// A port of our own, so a dev server or another checkout's run can't be tested
// by mistake. Kept in the environment because workers re-read this file.
process.env.BOTHWIRE_BROWSER_TEST_PORT ??= String(20000 + Math.floor(Math.random() * 20000));
const port = process.env.BOTHWIRE_BROWSER_TEST_PORT;

export default defineConfig({
  testDir: "e2e/browser",
  testMatch: "*.pw.ts",
  outputDir: "node_modules/.cache/playwright-results",
  globalSetup: "./e2e/browser/warmup.ts",
  fullyParallel: true,
  workers: process.env.CI ? 8 : 4,
  timeout: 15_000,
  retries: 0,
  forbidOnly: !!process.env.CI,
  reporter: "list",
  use: { baseURL: `http://localhost:${port}`, browserName: "chromium" },
  webServer: {
    command: `npx vite --port ${port} --strictPort`,
    url: `http://localhost:${port}`,
    reuseExistingServer: false,
  },
});
