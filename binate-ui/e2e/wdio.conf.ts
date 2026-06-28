import { spawn, spawnSync, ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, statSync } from "node:fs";
import { createConnection } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { browser } from "@wdio/globals";
import type { Options } from "@wdio/types";

const uiRoot = resolve(__dirname, "..");
const tauriRoot = resolve(uiRoot, "src-tauri");
const isWin = process.platform === "win32";
// Cargo emits `binate-ui.exe` on Windows, `binate-ui` everywhere else.
const tauriBinary = resolve(
  uiRoot,
  isWin
    ? "src-tauri/target/debug/binate-ui.exe"
    : "src-tauri/target/debug/binate-ui",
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
    // Use 'localhost' (not '127.0.0.1') so the OS resolver picks whichever
    // family the server bound to. On Windows + Node 22, vite ends up on ::1
    // only (Node's verbatim DNS keeps Win11's IPv6-first hosts ordering);
    // probing 127.0.0.1 directly would hang waiting on a port vite never
    // opened. The Tauri webview reaches devUrl via localhost too, so this
    // matches what the app actually does.
    const s = createConnection({ host: "localhost", port });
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
  // The batch-debug and interactive-debug specs inject their own Tauri event
  // listeners (and call commands like list_sessions) from the WebDriver-evaluated
  // context. On Windows the harness runs the bare debug binary and force-navigates
  // the webview to the raw http dev URL (a Win11/Node22 IPv6 workaround, see
  // onPrepare/before below); the bare binary has no dev-server awareness, so Tauri
  // treats that http origin as *remote* and the default capability denies
  // `event.listen`/invoke there (allowed on URL: local only). The injection only
  // succeeds when it wins a race against the forced navigation, so these two specs
  // are inherently flaky on Windows. Skip them there until the harness is fixed to
  // run the app on a local origin (see gh #52). scripting.e2e.ts still exercises
  // the named-pipe bridge end-to-end on Windows, and Linux runs all four specs.
  exclude: isWin
    ? [
        resolve(__dirname, "specs/batch-debug.e2e.ts"),
        resolve(__dirname, "specs/interactive-debug.e2e.ts"),
      ]
    : [],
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
      // WebKitWebDriver (the Linux backend for tauri-driver) does not implement
      // WebDriver BiDi: without this opt-out, wdio v9 injects
      // "webSocketUrl: true" which the driver rejects with
      // "Failed to match capabilities". msedgedriver (the Windows backend) does
      // implement BiDi, so the opt-out is unnecessary — and adding it on
      // Windows would just narrow capabilities for no reason.
      ...(isWin ? {} : { "wdio:enforceWebDriverClassic": true }),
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
      // On Windows, `npm` resolves to npm.cmd. Node 20+ rejects spawning
      // .cmd/.bat without shell:true (CVE-2024-27980 mitigation) — we get
      // `Error: spawn EINVAL`. Shell out only on Windows; args here are all
      // constants, so the shell-injection risk doesn't apply.
      //
      // --host 127.0.0.1: pin vite to IPv4. On Win11 + Node 22, vite defaults
      // to binding "localhost" → ::1 only; WebView2/Edge resolves localhost
      // IPv4-first for devUrl, so the Tauri window sees ECONNREFUSED and
      // shows a blank page. Forcing 127.0.0.1 makes vite, the readiness
      // probe, and the WebView2 navigation all use the same address.
      viteDev = spawn("npm", ["run", "dev", "--", "--port", String(VITE_PORT), "--strictPort", "--host", "127.0.0.1"], {
        cwd: uiRoot,
        stdio: [null, process.stdout, process.stderr],
        shell: isWin,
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

  // On Windows, tauri-driver + msedgedriver attach the WebDriver session
  // *before* Tauri navigates to devUrl, so the WebView2 context starts on
  // about:blank and never moves. Force the navigation explicitly. On Linux
  // (WebKitWebDriver), the initial navigation happens normally — skip this so
  // we don't double-load.
  before: async () => {
    if (isWin) {
      await browser.url(`http://127.0.0.1:${VITE_PORT}`);
    }
  },

  onComplete: () => {
    tauriDriver?.kill();
    viteDev?.kill();
  },
};
