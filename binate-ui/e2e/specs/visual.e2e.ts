// Visual-regression specs. Capture deterministic screenshots of key screens
// and compare them against committed baselines (e2e/visual/baseline/). Run via
// the normal e2e harness; the @wdio/visual-service (configured in wdio.conf.ts)
// provides browser.checkScreen / checkElement.
//
// These screens are chosen to be *deterministic*: they need no serial session,
// so there are no live byte counters, timestamps, or async data to flake on.
// Add session-dependent screens only with blockOut masks for the volatile bits.
//
// Updating baselines after an intentional UI change:
//   UPDATE_VISUAL_BASELINE=1 npm run e2e -- --spec e2e/specs/visual.e2e.ts
// then review + commit the changed PNGs under e2e/visual/baseline/.
import assert from "node:assert";
import { browser, $ } from "@wdio/globals";

// Allow a hair of antialiasing/subpixel noise between runs. Real regressions
// (color/layout/icon changes) move the mismatch well above this.
const MAX_MISMATCH = 0.05;

async function check(tag: string) {
  const result = await browser.checkScreen(tag);
  // With UPDATE_VISUAL_BASELINE=1 and no prior baseline, the service writes the
  // baseline and returns a non-numeric status — treat that as a pass.
  if (typeof result === "number") {
    assert.ok(
      result <= MAX_MISMATCH,
      `visual mismatch for "${tag}": ${result}% > ${MAX_MISMATCH}% (see e2e/visual/diff/)`,
    );
  }
}

// Baselines are captured on Linux (WebKitWebDriver). Windows runs the WebView2
// (Edge) backend, whose font rendering differs entirely, so the same baselines
// would never match — and there are no committed Windows baselines. Restrict
// visual regression to Linux; the Windows E2E job still runs the other specs.
const suite = process.platform === "win32" ? describe.skip : describe;

suite("Binate UI visual regression", () => {
  before(async () => {
    // Pin the window so screenshots are size-stable across machines. The Linux
    // backend (WebKitWebDriver) may not implement setWindowSize — ignore if so;
    // CI runs under a fixed-resolution Xvfb anyway.
    try {
      await browser.setWindowSize(1400, 900);
    } catch {
      /* driver does not support it; rely on the harness display size */
    }
    // Let first paint + i18n settle before the first capture.
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 15_000 });
    await browser.pause(800);
  });

  it("matches the home screen", async () => {
    await check("home");
  });

  it("matches the connection dialog", async () => {
    const newConn = await $('button[title="New Connection"]');
    await newConn.click();
    await browser.pause(600);
    await check("connection-dialog");
  });
});
