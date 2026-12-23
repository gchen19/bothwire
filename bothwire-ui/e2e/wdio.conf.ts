import { spawn, spawnSync, ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Socket } from "node:net";
import { setTimeout as delay } from "node:timers/promises";
import { browser } from "@wdio/globals";
import type { Options } from "@wdio/types";
import { cargoTargetDir } from "./cargoTarget";
import {
  BASELINE_FOLDER,
  BASELINE_IMAGE_NAME_FORMAT,
  enableBaselineUpdates,
} from "./visualBaseline";

// UPDATE_VISUAL_BASELINE=1 → the `--update-visual-baseline` argv flag the image
// comparison core honours, which overwrites baselines that already exist
// (gh #200). Must run at module scope: this file is imported by every worker
// process, and it's that process's argv the check reads at capture time.
const updatingBaselines = enableBaselineUpdates();

// WebDriver port for tauri-driver. Fixed 4444 by default, but overridable via
// BOTHWIRE_WDIO_PORT so a local e2e run and a CI job on the same box (or two local
// runs) don't collide on one driver — scripts/e2e.{sh,ps1} allocate a free port
// per run and export it. Both the tauri-driver we spawn and the wdio client below
// use this one value. (gh #134)
const WDIO_PORT = Number(process.env.BOTHWIRE_WDIO_PORT) || 4444;
// The port tauri-driver runs the underlying native WebDriver (msedgedriver /
// WebKitWebDriver) on. Also per-run so concurrent runs don't collide on the
// fixed 4445 default. scripts/e2e.{sh,ps1} allocate it; otherwise derive it.
const WDIO_NATIVE_PORT =
  Number(process.env.BOTHWIRE_WDIO_NATIVE_PORT) || WDIO_PORT + 1;

// Where the app under test keeps its settings. Each spec starts with the file
// absent: a panel one spec left open would otherwise be open in the next one,
// whose click on the toggle then closes it (gh #356). Workers inherit the path
// from the launcher through the environment, and so does the app.
process.env.BOTHWIRE_SETTINGS_FILE ??= join(tmpdir(), `bothwire-e2e-settings-${process.pid}.json`);
const settingsFile = process.env.BOTHWIRE_SETTINGS_FILE;

// Poll until tauri-driver is actually accepting TCP connections on `port`,
// instead of a fixed sleep. The old `await delay(1500)` raced the driver's
// startup under CI load — when the driver wasn't up yet, every spec died with
// "Unable to connect to http://127.0.0.1:4444" (gh #134, #136). Resolve as soon
// as one connection succeeds; throw a clear message if it never comes up.
async function waitForPort(port: number, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let lastErr: unknown;
  while (Date.now() < deadline) {
    const ok = await new Promise<boolean>((res) => {
      const sock = new Socket();
      const done = (v: boolean, err?: unknown) => {
        lastErr = err ?? lastErr;
        sock.destroy();
        res(v);
      };
      sock.setTimeout(1000);
      sock.once("connect", () => done(true));
      sock.once("timeout", () => done(false));
      sock.once("error", (e) => done(false, e));
      sock.connect(port, "127.0.0.1");
    });
    if (ok) return;
    await delay(250);
  }
  throw new Error(
    `tauri-driver did not start listening on 127.0.0.1:${port} within ` +
      `${timeoutMs}ms${lastErr ? ` (last error: ${String(lastErr)})` : ""}`,
  );
}

// The local origin the embedded app serves from on Windows (WebView2). Tauri v2
// maps the bundled frontend to this virtual host; on Linux/macOS it's
// `tauri://localhost` instead. Only Windows needs an explicit navigation to it
// (see the `before` hook).
const WIN_APP_URL = "http://tauri.localhost/";

const uiRoot = resolve(__dirname, "..");
const tauriRoot = resolve(uiRoot, "src-tauri");
const isWin = process.platform === "win32";

// The cargo target dir is NOT always `src-tauri/target` (a runner may redirect it
// via CARGO_TARGET_DIR / `.cargo/config.toml`), so resolve the binary from the
// authoritative location cargo reports — shared with the coexistence spec so both
// agree. See e2e/cargoTarget.ts for the full rationale (gh #92).
// Cargo emits `bothwire-ui.exe` on Windows, `bothwire-ui` everywhere else.
const tauriBinary = resolve(
  cargoTargetDir(tauriRoot),
  "debug",
  isWin ? "bothwire-ui.exe" : "bothwire-ui",
);
const screenshotsDir = resolve(__dirname, "screenshots");

if (!existsSync(screenshotsDir)) {
  mkdirSync(screenshotsDir, { recursive: true });
}

let tauriDriver: ChildProcess | undefined;

export const config: Options.Testrunner = {
  runner: "local",
  tsConfigPath: resolve(__dirname, "tsconfig.json"),
  specs: [resolve(__dirname, "specs/**/*.e2e.ts")],
  // All four specs run on every platform, including the script-bridge specs
  // (batch-debug / interactive-debug) that inject Tauri event listeners and
  // call commands from the WebDriver-evaluated context. Those used to be flaky
  // on Windows (gh #52, #92): the harness ran the *dev* binary, whose webview
  // loads the vite devUrl — a remote http origin — and on Windows additionally
  // force-navigated the webview there. Tauri then classified the origin as
  // remote, and the injected `event.listen`/`invoke` calls raced against
  // remote-origin IPC routing on WebView2. We now run the app with its frontend
  // EMBEDDED so the webview loads a *local* origin (`tauri://localhost` on
  // Linux, `http://tauri.localhost` on Windows — see onPrepare + the `before`
  // hook), so the default capability applies normally and the IPC round-trips
  // deterministically on every platform.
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
      // Force classic WebDriver (opt out of BiDi) on every platform.
      // - Linux: WebKitWebDriver doesn't implement BiDi at all; without this,
      //   wdio v9 injects "webSocketUrl: true" which the driver rejects with
      //   "Failed to match capabilities".
      // - Windows: msedgedriver *does* implement BiDi, but routing
      //   `browser.executeAsync` (Tauri `invoke`/event injection) through BiDi's
      //   `script.callFunction` is pathologically slow there — each call took
      //   30–60s, so the script-bridge specs blew their 120s timeout (gh #92).
      //   Classic `execute`/`executeAsync` returns immediately. DOM selectors
      //   were always fast; only the BiDi script path was slow.
      "wdio:enforceWebDriverClassic": true,
    } as WebdriverIO.Capabilities,
  ],
  logLevel: "info",
  bail: 0,
  waitforTimeout: 10_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 3,
  hostname: "127.0.0.1",
  port: WDIO_PORT,
  framework: "mocha",
  reporters: ["spec"],
  // Visual-regression service (used by specs/visual.e2e.ts). Baselines live in
  // e2e/visual/baseline/ and are committed; each run diffs against them.
  // Regenerate after an intentional UI change with UPDATE_VISUAL_BASELINE=1
  // (see the header of specs/visual.e2e.ts).
  //
  // Register on non-Windows ONLY. The visual specs are skipped on Windows
  // (specs/visual.e2e.ts), so the service has nothing to do there — but merely
  // loading it adds per-session setup (a screenshot-based device-pixel-ratio
  // probe + window resize) that contends with the already-slow WebView2
  // renderer on the CI box. With it loaded, the script-bridge diagnostic specs
  // (batch-debug / interactive-debug), which poll the webview via
  // `executeAsync` while a real Python batch floods serial data, blow
  // chromedriver's 30s "receiving message from renderer" timeout and the run
  // fails + retries (gh #96). Scoping it off Windows restores the green,
  // 2.5-min behavior those specs had before the visual harness landed.
  services: isWin
    ? []
    : [
    [
      "visual",
      {
        baselineFolder: BASELINE_FOLDER,
        screenshotPath: resolve(__dirname, "visual", ".tmp"),
        // Stable, machine-independent filenames so committed baselines match.
        formatImageName: BASELINE_IMAGE_NAME_FORMAT,
        // Covers only the ABSENT case — a brand-new tag with no committed PNG.
        // Overwriting an existing baseline is the argv flag's job (see
        // enableBaselineUpdates above); this alone was the gh #200 silent no-op.
        autoSaveBaseline: updatingBaselines,
        // Determinism: stop animations/caret blink and hide scrollbars so only
        // real UI changes move the pixel diff.
        disableCSSAnimation: true,
        hideScrollBars: true,
        // Sensitivity calibration (gh #102). A global text-colour change
        // (#d4d4d4 → #f0f0f0, 28 uses) slipped under the old 0.05% threshold
        // because (a) text is a small pixel fraction of a 1400×900 screen and
        // (b) the default antialiasing tolerance discounts exactly the thin
        // glyph-edge pixels where the luma delta lives. Stop discounting them,
        // and report the raw (un-rounded) mismatch so sub-rounding diffs don't
        // floor to 0. Safe because baselines + CI render on the SAME pinned
        // Xvfb runner, so antialiasing noise between runs is ~0.
        compareOptions: {
          ignoreAntialiasing: false,
          ignoreColors: false,
          rawMisMatchPercentage: true,
        },
      },
    ],
  ],
  mochaOpts: {
    ui: "bdd",
    timeout: 120_000,
  },

  onPrepare: async () => {
    // Build the app with its frontend EMBEDDED so the webview loads a *local*
    // origin (tauri://localhost / http://tauri.localhost) rather than a dev
    // binary that loads the vite devUrl (a remote http origin needing a running
    // dev server). `tauri build` runs the configured beforeBuildCommand
    // (npm run build → dist/) and bakes those assets into the binary.
    //
    // ALWAYS build — never reuse an existing target/debug binary. On the Windows
    // runners `clean:false` preserves target/ between runs, and the
    // `binate-win-e2e` label spans two boxes, so the prebuilt binary on the box
    // this job lands on may be a stale *dev* binary (no embedded assets). Running
    // such a binary makes every spec fail with Tauri's "asset not found:
    // index.html" empty page. `tauri build` is incremental (cargo reuses
    // artifacts), so re-running it when already current is cheap; correctness
    // beats the old mtime-skip that let a wrong-kind binary through (gh #92).
    //
    // --debug keeps the fast dev compile profile; --no-bundle skips the
    // installer toolchains (we only need the bare binary to drive via WebDriver).
    // On Windows, `npx` resolves to npx.cmd, which Node 20+ refuses to spawn
    // without shell:true (CVE-2024-27980 mitigation — surfaces as `spawn EINVAL`);
    // the args here are all constants, so there's no shell-injection risk.
    console.log("[wdio] tauri build --debug --no-bundle (embedded frontend)");
    const result = spawnSync(
      "npx",
      ["tauri", "build", "--debug", "--no-bundle"],
      { cwd: uiRoot, stdio: "inherit", shell: isWin },
    );
    if (result.status !== 0) {
      throw new Error(`tauri build failed with status ${result.status}`);
    }
    if (!process.env.SKIP_TAURI_DRIVER) {
      tauriDriver = spawn(
        "tauri-driver",
        [
          "--port",
          String(WDIO_PORT),
          "--native-port",
          String(WDIO_NATIVE_PORT),
        ],
        { stdio: [null, process.stdout, process.stderr] },
      );
      // If the driver exits early (e.g. the port is already taken by an orphan
      // from an aborted run), surface it instead of hanging until the poll's
      // timeout with a vague message.
      tauriDriver.once("exit", (code) => {
        if (code != null && code !== 0) {
          console.error(`[wdio] tauri-driver exited early with code ${code}`);
        }
      });
      await waitForPort(WDIO_PORT, 30_000);
    }
  },

  // Runs once per spec file, before its app starts.
  beforeSession: () => {
    rmSync(settingsFile, { force: true });
  },

  // On Windows, msedgedriver attaches the WebDriver session to the WebView2
  // context while it's still on the initial `about:blank`, *before* Tauri
  // navigates the window to the app — and it never follows that navigation, so
  // every selector times out. Force the navigation explicitly to the embedded
  // app's origin. This is `http://tauri.localhost` (the bundled-frontend virtual
  // host) — a *local* origin — not the old vite devUrl, so the default
  // capability applies and IPC isn't subject to the remote-origin race
  // (gh #52, #92). On Linux, WebKitWebDriver auto-loads the app's
  // `tauri://localhost` when the session starts, so no kick is needed.
  before: async () => {
    if (isWin) {
      await browser.url(WIN_APP_URL);
    }
  },

  onComplete: () => {
    tauriDriver?.kill();
    rmSync(settingsFile, { force: true });
  },
};
