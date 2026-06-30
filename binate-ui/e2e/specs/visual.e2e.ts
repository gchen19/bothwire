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

// Default tolerance. Tightened from 0.05% to 0.0% (gh #102): baselines and CI
// render on the SAME pinned Xvfb runner, so a correct screen diffs to exactly
// 0%. A near-zero floor here is what lets a small-but-global change (e.g. a
// whole-screen text-colour shift) actually fail instead of hiding under a
// generous budget. Combined with compareOptions.ignoreAntialiasing=false in
// wdio.conf.ts (which stops discounting glyph-edge pixels), a single-token
// colour change now trips the gate.
const MAX_MISMATCH = 0.0;

// Escape hatch for any screen that proves irreducibly noisy on the runner
// (e.g. a sub-pixel font-hinting jitter). Prefer a tiny per-screen bump here
// over loosening the global default. Keep values as small as the screen allows.
const PER_SCREEN: Record<string, number> = {};

type Rect = { x: number; y: number; width: number; height: number };

async function check(tag: string, opts: { blockOut?: Rect[] } = {}) {
  const result = await browser.checkScreen(tag, opts);
  // With UPDATE_VISUAL_BASELINE=1 and no prior baseline, the service writes the
  // baseline and returns a non-numeric status — treat that as a pass.
  if (typeof result === "number") {
    const limit = PER_SCREEN[tag] ?? MAX_MISMATCH;
    assert.ok(
      result <= limit,
      `visual mismatch for "${tag}": ${result}% > ${limit}% (see e2e/visual/diff/)`,
    );
  }
}

// A padded screen-space rectangle for an element, for use as a blockOut mask
// over a volatile region. Computed at runtime from the live layout so it
// survives layout tweaks (no hardcoded coordinates).
async function maskOf(selector: string): Promise<Rect> {
  const el = await $(selector);
  await el.waitForExist({ timeout: 10_000 });
  const loc = await el.getLocation();
  const size = await el.getSize();
  return {
    x: Math.max(0, Math.round(loc.x) - 2),
    y: Math.max(0, Math.round(loc.y) - 2),
    width: Math.round(size.width) + 4,
    height: Math.round(size.height) + 4,
  };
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
    // The Serial port dropdown lists attached ports (real adapters + the e2e
    // virtual ports), which vary by machine/hardware, so its rendered text is
    // not deterministic. Mask it; the rest of the dialog is gated strictly.
    // (#101 generalizes this masking to the other session-dependent screens.)
    const portMask = await maskOf('[data-testid="serial-port-select"]');
    await check("connection-dialog", { blockOut: [portMask] });
  });
});
