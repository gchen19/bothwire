import { spawn, spawnSync, ChildProcess } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { createConnection } from "node:net";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import type { Options } from "@wdio/types";

const uiRoot = resolve(__dirname, "..");
const tauriBinary = resolve(
  uiRoot,
  "src-tauri/target/debug/macterm-ui",
);
const screenshotsDir = resolve(__dirname, "screenshots");

if (!existsSync(screenshotsDir)) {
  mkdirSync(screenshotsDir, { recursive: true });
}

// The debug binary loads its frontend from devUrl (http://localhost:1421).
// Tauri release builds embed the frontend, but release builds require
// the repo's TypeScript to be clean — currently some files don't compile,
// so the e2e harness runs vite dev and launches the debug binary against it.
const VITE_PORT = 1421;

let tauriDriver: ChildProcess | undefined;
let viteDev: ChildProcess | undefined;

function portOpen(port: number): Promise<boolean> {
  return new Promise((r) => {
    const s = createConnection({ host: "127.0.0.1", port });
    s.once("connect", () => { s.destroy(); r(true); });
    s.once("error", () => r(false));
  });
}

async function waitForVite(timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await portOpen(VITE_PORT)) return;
    await delay(300);
  }
  throw new Error(`vite dev server did not start on port ${VITE_PORT}`);
}

export const config: Options.Testrunner = {
  runner: "local",
  tsConfigPath: resolve(__dirname, "tsconfig.json"),
  specs: [resolve(__dirname, "specs/**/*.e2e.ts")],
  maxInstances: 1,
  capabilities: [
    {
      "tauri:options": {
        application: tauriBinary,
      },
      browserName: "wry",
      // WebKitWebDriver (Linux backend for tauri-driver) does not implement
      // WebDriver BiDi. Without this opt-out, wdio v9 injects
      // "webSocketUrl: true" which the driver rejects with
      // "Failed to match capabilities".
      "wdio:enforceWebDriverClassic": true,
    } as WebdriverIO.Capabilities,
  ],
  logLevel: "info",
  bail: 0,
  waitforTimeout: 10_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 3,
  hostname: "127.0.0.1",
  port: 4444,
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: {
    ui: "bdd",
    timeout: 120_000,
  },

  onPrepare: async () => {
    if (!existsSync(tauriBinary)) {
      spawnSync("cargo", ["build", "--manifest-path", "src-tauri/Cargo.toml"], {
        cwd: uiRoot,
        stdio: "inherit",
      });
    }
    if (!(await portOpen(VITE_PORT))) {
      viteDev = spawn("npm", ["run", "dev", "--", "--port", String(VITE_PORT), "--strictPort"], {
        cwd: uiRoot,
        stdio: [null, process.stdout, process.stderr],
      });
      await waitForVite();
    }
    if (!process.env.SKIP_TAURI_DRIVER) {
      tauriDriver = spawn("tauri-driver", [], {
        stdio: [null, process.stdout, process.stderr],
      });
      await delay(1500);
    }
  },

  onComplete: () => {
    tauriDriver?.kill();
    viteDev?.kill();
  },
};
