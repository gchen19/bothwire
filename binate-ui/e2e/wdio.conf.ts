import { spawn, spawnSync, ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, statSync } from "node:fs";
import { createConnection } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import type { Options } from "@wdio/types";

const uiRoot = resolve(__dirname, "..");
const tauriRoot = resolve(uiRoot, "src-tauri");
const tauriBinary = resolve(
  uiRoot,
  "src-tauri/target/debug/binate-ui",
);
const screenshotsDir = resolve(__dirname, "screenshots");

if (!existsSync(screenshotsDir)) {
  mkdirSync(screenshotsDir, { recursive: true });
}

function newestMtime(paths: string[]): number {
  let newest = 0;
  const walk = (p: string) => {
    let s;
    try { s = statSync(p); } catch { return; }
    if (s.isDirectory()) {
      for (const entry of readdirSync(p, { withFileTypes: true })) {
        if (entry.name === "target" || entry.name.startsWith(".")) continue;
        walk(join(p, entry.name));
      }
    } else if (s.isFile()) {
      if (s.mtimeMs > newest) newest = s.mtimeMs;
    }
  };
  for (const p of paths) walk(p);
  return newest;
}

function needsRebuild(): { rebuild: boolean; reason: string } {
  if (!existsSync(tauriBinary)) {
    return { rebuild: true, reason: "binary missing" };
  }
  const binaryMtime = statSync(tauriBinary).mtimeMs;
  const sourceMtime = newestMtime([
    resolve(tauriRoot, "src"),
    resolve(tauriRoot, "Cargo.toml"),
    resolve(tauriRoot, "Cargo.lock"),
    resolve(tauriRoot, "build.rs"),
    resolve(tauriRoot, "tauri.conf.json"),
  ]);
  if (sourceMtime > binaryMtime) {
    return { rebuild: true, reason: "sources newer than binary" };
  }
  return { rebuild: false, reason: "binary up-to-date" };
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
  // Specs that open the shared virtual serial port can transiently fail if the
  // previous spec's app hasn't released the exclusive port lock yet. Retry once;
  // retried specs are deferred to the end of the queue (default), by which point
  // the port is free.
  specFileRetries: 1,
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
    const check = needsRebuild();
    if (check.rebuild) {
      console.log(`[wdio] cargo build (${check.reason})`);
      const result = spawnSync("cargo", ["build", "--manifest-path", "src-tauri/Cargo.toml"], {
        cwd: uiRoot,
        stdio: "inherit",
      });
      if (result.status !== 0) {
        throw new Error(`cargo build failed with status ${result.status}`);
      }
    } else {
      console.log(`[wdio] skipping cargo build (${check.reason})`);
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
