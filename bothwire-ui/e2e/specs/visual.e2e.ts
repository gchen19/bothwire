// Visual-regression specs. Capture deterministic screenshots of key screens
// and compare them against committed baselines (e2e/visual/baseline/). Run via
// the normal e2e harness; the @wdio/visual-service (configured in wdio.conf.ts)
// provides browser.checkScreen / checkElement.
//
// These screens are chosen to be *deterministic*: they need no serial session,
// so there are no live byte counters, timestamps, or async data to flake on.
// Add session-dependent screens only with blockOut masks for the volatile bits.
//
// Each screen is captured in BOTH themes (gh #104): the dark baseline keeps its
// original tag (e.g. "home"), the light baseline gets a "-light" suffix
// (e.g. "home-light"). check() flips <html data-theme> between captures.
//
// Updating baselines after an intentional UI change — THREE steps, all of them
// required:
//
//   1. Capture, ON THE LINUX MACHINE THE BASELINES COME FROM
//      (docs/dev/VisualRegressionTesting.md). Baselines captured on a dev Mac produce a font/AA
//      rendering that machine can never match at this file's 0% tolerance.
//        UPDATE_VISUAL_BASELINE=1 npm run e2e -- --spec e2e/specs/visual.e2e.ts
//   2. VERIFY, without the flag:
//        npm run e2e -- --spec e2e/specs/visual.e2e.ts
//      This step is not optional. During an update run every screen "passes"
//      trivially — the service forces the reported mismatch to 0 once it has
//      written the new baseline — so the capture run alone proves nothing. Only
//      a clean compare run shows the fresh baselines reproduce at 0%.
//   3. Review + commit the changed PNGs under e2e/visual/baseline/.
//
// Three screens are captured at several widths (gh #243) — see
// RESPONSIVE_WIDTHS below. The visual service names each baseline by the
// captured size, so those tags produce one PNG per width with no extra
// bookkeeping. The Xvfb screen must therefore be at least as wide as the widest
// entry; scripts/e2e.sh sets it via BOTHWIRE_XVFB_SCREEN.
//
// Baselines are only reproducible because the harness isolates the IPC socket
// namespace (gh #262). Without it the app under test discovers gh #186 external
// sessions belonging to any other Bothwire on the host and adds a row to the
// sessions pane — measured at the time: one stray `bothwire direct` failed 9 of 9
// screens. If a capture ever shows an unexpected sessions-pane row, check that
// BOTHWIRE_SOCKET_DIR is still being exported by scripts/e2e.sh.
//
// The capture step rewrites baselines even when they already exist — see
// e2e/visualBaseline.ts, which turns the env var into the argv flag the image
// comparison core honours. Before gh #200 it only set `autoSaveBaseline`, which
// writes absent baselines and silently compares against existing ones, so step 1
// wrote nothing at all. Only tags a run captures are rewritten, so a
// `--spec`/grep subset leaves every other baseline alone.
import assert from "node:assert";
import { browser, $ } from "@wdio/globals";
import { updatingBaselines } from "../visualBaseline";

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

// ---- Responsive capture (gh #243) ------------------------------------------
// Until this, every baseline was captured at exactly one width, so the suite
// could not fail on a width bug — which is what gh #235 (decoder toolbar
// overflows its pane and is clipped) and gh #239 (serial toolbar silently wraps
// to a second row) both are. They were found by a human looking at a
// screenshot; these widths are what makes them fail on their own.
//
// Chosen for what each one exercises, not for being round numbers:
//   900 — SIDEBAR_AUTO_RAIL_BREAKPOINT (gh #202): an `expanded` sessions pane
//         renders as the rail below this, so it is the narrowest *supported*
//         layout rather than an arbitrary small size.
//  1200 — between the breakpoints, where horizontal pressure on the toolbar
//         first shows up.
//  1400 — the historical capture width. Keeping it in the set means the
//         existing baselines stay valid and keep gating.
//  1920 — a full-width desktop, where the panes reach their intended
//         proportions and nothing is under pressure.
//
// Deliberately applied to three screens only. Every screen at every width would
// take 18 baselines to 72, and most of the extra carry no signal — the
// connection dialog is a fixed-width centred modal, and the Modbus panel's
// layout does not reflow. These three are where controls compete for
// horizontal space.
const RESPONSIVE_WIDTHS = [900, 1200, 1400, 1920] as const;

/** Every capture is this tall; only width varies. */
const CAPTURE_HEIGHT = 900;

/** The width the suite sits at outside a responsive sweep. */
const BASE_WIDTH = 1400;

/**
 * Resize the window and *prove it took effect*.
 *
 * This assertion is the point, not a formality. @wdio/visual-service names each
 * baseline by the captured size (`home-1400x900.png`), so a `setWindowSize`
 * that silently no-ops would make every width write to the same filename: each
 * capture would overwrite the last and the compare run would report a clean
 * pass over a single width. That is precisely the silent-success this issue
 * exists to remove, so a resize that does not happen must be loud.
 */
async function setViewportWidth(width: number) {
  await browser.setWindowSize(width, CAPTURE_HEIGHT);
  // Let the resize land, then let the app's own matchMedia listeners and
  // ResizeObservers re-render before anything is measured or captured.
  await browser.pause(500);

  const inner = await browser.execute(() => window.innerWidth);
  assert.ok(
    Math.abs(inner - width) <= RESIZE_TOLERANCE,
    `window did not resize to ${width}px (innerWidth=${inner}). Baselines ` +
      `would collide under one filename. Check that the Xvfb screen is at ` +
      `least ${width}px wide (BOTHWIRE_XVFB_SCREEN in scripts/e2e.sh) and that ` +
      `the driver implements setWindowSize.`,
  );
}

// Window chrome is absent under bare Xvfb (no window manager), so innerWidth
// should equal the requested width exactly. A couple of pixels of slack keeps
// this from turning into a scrollbar-width puzzle without letting a genuine
// no-op through — a failed resize is off by hundreds.
const RESIZE_TOLERANCE = 4;

/**
 * Capture one screen across every responsive width, in both themes.
 *
 * Masks are recomputed after each resize rather than passed in: `maskOf` reads
 * the live layout, and the regions being masked (the terminal canvas, the modem
 * LEDs) move and change size as the window narrows. Reusing rects computed at
 * one width would mask the wrong pixels at the next.
 */
async function checkResponsive(tag: string, ...maskSelectors: string[]) {
  // Restore the base width even when a capture fails. Without this, a mismatch
  // at a narrow width leaves the window there, and every later test fails on
  // "element not clickable" instead of reporting its own result.
  try {
    for (const width of RESPONSIVE_WIDTHS) {
      await setViewportWidth(width);
      const blockOut = maskSelectors.length ? await masksOf(...maskSelectors) : [];
      await check(tag, blockOut.length ? { blockOut } : {});
    }
  } finally {
    await setViewportWidth(BASE_WIDTH);
  }
}

/**
 * Move the pointer off every control, and prove it left.
 *
 * Nothing positions the pointer before a capture, so it sits wherever Xvfb or
 * the last click left it. If that is over a control, the baseline records the
 * control's `:hover` style, and any layout shift then changes which control
 * lights up. The top-left corner holds no control on any captured screen.
 */
async function parkPointer() {
  await browser.action("pointer").move({ x: 1, y: 1 }).perform();
  // Outlast the hover transitions (0.15s) before anything is captured.
  await browser.pause(250);
  const hovered = await browser.execute(() => {
    const el = document.querySelector(
      'button:hover, a:hover, input:hover, select:hover, [role="tab"]:hover, [role="separator"]:hover',
    );
    return el ? el.outerHTML.slice(0, 120) : null;
  });
  assert.equal(hovered, null, `pointer is still over a control: ${hovered}`);
}

async function checkOne(tag: string, opts: { blockOut?: Rect[] } = {}) {
  await parkPointer();
  if (updatingBaselines) {
    // Say so per screen. The silent no-op this replaced (gh #200) was hard to
    // spot precisely because an update run and a passing compare run looked
    // identical in the output.
    console.log(`[visual] UPDATE_VISUAL_BASELINE=1 — rewriting baseline "${tag}"`);
  }
  const result = await browser.checkScreen(tag, opts);
  // On an update run the service reports 0 (or a non-numeric status when it had
  // to create the baseline outright), so the assert below always passes and
  // nothing is actually compared — step 2 in the header (a run WITHOUT the flag)
  // is what verifies the fresh baselines.
  if (typeof result === "number") {
    const limit = PER_SCREEN[tag] ?? MAX_MISMATCH;
    assert.ok(
      result <= limit,
      `visual mismatch for "${tag}": ${result}% > ${limit}% (see e2e/visual/diff/)`,
    );
  }
}

// Flip the live theme by setting <html data-theme> and firing the same event
// the app uses (gh #104). The chrome on these screens is pure `var(--token)`,
// so it restyles immediately; no session/xterm canvas is shown here, so there's
// nothing whose color is set imperatively at element-creation time.
async function setTheme(theme: "dark" | "light") {
  await browser.execute((t) => {
    document.documentElement.dataset.theme = t;
    window.dispatchEvent(new Event("bothwire-theme"));
  }, theme);
  await browser.pause(250);
}

// Capture each screen in BOTH themes against per-theme baselines (dark keeps the
// original tag, light gets a "-light" suffix), then restore dark so the next
// navigation step looks normal. Masks are layout-derived and theme-independent,
// so the same blockOut rects apply to both captures.
async function check(tag: string, opts: { blockOut?: Rect[] } = {}) {
  await setTheme("dark");
  await checkOne(tag, opts);
  await setTheme("light");
  await checkOne(`${tag}-light`, opts);
  await setTheme("dark");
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

// Mask several elements; selectors with no match are skipped (so a screen can
// list every potentially-volatile region without failing when one is absent).
async function masksOf(...selectors: string[]): Promise<Rect[]> {
  const out: Rect[] = [];
  for (const sel of selectors) {
    if (await $(sel).isExisting()) out.push(await maskOf(sel));
  }
  return out;
}

// Click an element by selector once it's clickable (small nav helper).
async function tap(selector: string) {
  const el = await $(selector);
  await el.waitForClickable({ timeout: 10_000 });
  await el.click();
}

// Baselines are captured on Linux (WebKitWebDriver). Windows runs the WebView2
// (Edge) backend, whose font rendering differs entirely, so the same baselines
// would never match — and there are no committed Windows baselines. Restrict
// visual regression to Linux; the Windows E2E job still runs the other specs.
const suite = process.platform === "win32" ? describe.skip : describe;

suite("Bothwire UI visual regression", () => {
  before(async () => {
    // Pin the window so screenshots are size-stable across machines.
    //
    // This used to swallow a setWindowSize failure and fall back to whatever
    // size the display happened to be. That hedge is no longer safe: the
    // responsive screens (gh #243) rely on resize actually working, and a
    // silent no-op would make several widths write to one baseline filename.
    // setViewportWidth asserts, so a driver that cannot resize fails here with
    // a clear reason instead of producing quietly wrong baselines.
    await setViewportWidth(BASE_WIDTH);
    // Let first paint + i18n settle before the first capture.
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 15_000 });
    // The home launcher (gh #240) fills itself from two async commands. Wait for
    // the list section rather than trusting a pause: capturing between the
    // wordmark and the ports would bake a half-rendered screen into the
    // baseline, and it would reproduce often enough to look fine.
    //
    // Its content is deterministic here only because `scripts/e2e.sh` exports
    // BOTHWIRE_PORTS_ONLY=1 — see `available_ports` in src-tauri/src/serial.rs.
    // Without it this box contributes forty-odd ports of real hardware.
    const ports = await $('[data-testid="home-ports"]');
    await ports.waitForExist({ timeout: 15_000 });
    await browser.pause(800);
  });

  it("matches the home screen", async () => {
    await checkResponsive("home");
  });

  it("matches the connection dialog (serial tab)", async () => {
    await tap('button[title="New Connection"]');
    await browser.pause(600);
    // The Serial port dropdown lists attached ports (real adapters + the e2e
    // virtual ports), which vary by machine/hardware, so its rendered text is
    // not deterministic. Mask it; the rest of the dialog is gated strictly.
    const portMask = await maskOf('[data-testid="serial-port-select"]');
    await check("connection-dialog", { blockOut: [portMask] });
  });

  it("matches the connection dialog (SSH tab)", async () => {
    // The dialog is still open from the previous test.
    await tap('[data-testid="tab-ssh"]');
    await browser.pause(400);
    // SSH form is host/username/identity inputs — fully deterministic.
    await check("connection-dialog-ssh");
  });

  it("matches the connection dialog (router tab)", async () => {
    await tap('[data-testid="tab-router"]');
    await browser.pause(400);
    // Two port dropdowns reflect attached hardware — mask both.
    const masks = await masksOf(
      '[data-testid="router-port-a"]',
      '[data-testid="router-port-b"]',
    );
    await check("connection-dialog-router", { blockOut: masks });
    // Close the dialog so the Modbus screens start from a clean window.
    await tap("button=Cancel");
    await browser.pause(300);
  });

  // The Modbus panel (and the toolbar that holds Settings) is reached via the
  // dialog's Modbus tab — the toolbar only renders once a session exists OR the
  // Modbus panel is open, so these must run before the settings screen.
  it("matches the Modbus client panel", async () => {
    await tap('button[title="New Connection"]');
    await tap('[data-testid="tab-modbus"]');
    await tap('[data-testid="connect-btn"]'); // "Open Modbus Panel"
    await $('[data-testid="modbus-panel"]').then((el) =>
      el.waitForExist({ timeout: 10_000 }),
    );
    await browser.pause(500);
    // The serial-RTU port dropdown lists attached ports, and — being an
    // auto-width <select> — its rendered width tracks the longest port name.
    // On this bench the attached hardware genuinely changes between runs (USB
    // devices come and go), which shifts every sibling field in the connection
    // row. Mask the whole .modbus-form row (a full-width flex container whose
    // own rect is layout-stable) rather than just the dropdown, so hardware
    // churn can't move gated pixels. blockOut is applied to baseline AND
    // actual at compare time, so this needs no baseline refresh.
    const masks = await masksOf(".modbus-form");
    await check("modbus-client", { blockOut: masks });
  });

  it("matches the Modbus server / simulator panel", async () => {
    await tap('//button[@role="tab" and normalize-space()="Server / Simulator"]');
    await browser.pause(500);
    // Start-simulator form is host/port inputs — deterministic.
    await check("modbus-server");
    // Switch back to client mode so the toolbar stays and the next screen is clean.
    await tap('//button[@role="tab" and normalize-space()="Client"]');
    await browser.pause(300);
  });

  it("matches the settings panel", async () => {
    // The toolbar is visible now (Modbus panel is open), so Settings is reachable.
    await tap('[data-testid="settings-open"]');
    await browser.pause(500);
    // Mask any default-serial-config port dropdown if present (hardware-derived),
    // plus the Modbus connection row visible behind the modal — its port
    // dropdown auto-sizes to the attached hardware and shifts its siblings
    // (see the modbus-client screen above).
    const masks = await masksOf(
      '[data-testid="settings-default-port"]',
      ".modbus-form",
    );
    await check("settings", { blockOut: masks });
    await tap('[data-testid="settings-close"]');
    await browser.pause(300);
  });

  // ---- Connected-session screens (gh #92) ----
  // These need a live serial session, so they use the e2e virtual serial port
  // pool (BOTHWIRE_E2E_PORTS, created by scripts/e2e.sh). Index 3 is reserved for
  // this spec — 0/1/2 belong to batch-debug / interactive-debug / scripting, and
  // 4 to a11y.e2e.ts. Ports are exclusive, so two specs sharing one index makes
  // the loser's connect fail outright (gh #245).
  //
  // A freshly connected session is deterministic: the virtual port drains and
  // never transmits, so TX/RX stay at 0 and the hex + decoder panes stay empty.
  // Two regions still get masked:
  //  - .terminal-container: the xterm cursor is canvas-drawn with
  //    cursorBlink:true, so disableCSSAnimation can't freeze it, and its
  //    rendering also depends on focus state.
  //  - .modem-signals: the CTS/DSR/DCD LEDs reflect the pty's modem-line state,
  //    which is driver-dependent and polled on a 1s timer.
  // The port path itself (/tmp/bothwire-e2e-tty-3, in the sidebar + status bar)
  // is fixed by scripts/e2e.sh, so it needs no mask.

  it("matches a connected session with hex + decoder panes", async () => {
    // Close the Modbus panel (left open by the earlier screens) so the
    // terminal layout is visible again, then connect to the virtual port.
    await tap('[data-testid="modbus-toggle"]');
    await browser.pause(300);

    await tap('button[title="New Connection"]');
    // The dialog keeps its last-used tab (the Modbus screens left it on the
    // Modbus tab) — switch back to Serial explicitly.
    await tap('[data-testid="tab-serial"]');
    await browser.pause(300);
    const e2ePort = (process.env.BOTHWIRE_E2E_PORTS || "")
      .split(",")
      .filter(Boolean)[3];
    if (e2ePort) {
      const portSel = await $('[data-testid="serial-port-select"]');
      await portSel.waitForExist({ timeout: 10_000 });
      await portSel.selectByAttribute("value", e2ePort);
    }
    await tap('[data-testid="connect-btn"]');

    // The serial toolbar renders once the session is up; reveal both panes.
    const hexToggle = await $('[data-testid="hex-view-toggle"]');
    await hexToggle.waitForClickable({ timeout: 15_000 });
    await tap('[data-testid="hex-view-toggle"]');
    await tap('[data-testid="decoder-toggle"]');
    await $('[data-testid="hex-view"]').then((el) =>
      el.waitForExist({ timeout: 10_000 }),
    );
    await $('[data-testid="decoder-pane"]').then((el) =>
      el.waitForExist({ timeout: 10_000 }),
    );
    await browser.pause(800);

    await checkResponsive("hex-decoder", ".terminal-container", ".modem-signals");
  });

  it("matches the script panel", async () => {
    // The session (and its hex + decoder panes) stays open from the previous
    // test; the script panel spans the bottom, matching the reference layout.
    await tap('[data-testid="script-toggle"]');
    await $('[data-testid="script-panel"]').then((el) =>
      el.waitForExist({ timeout: 10_000 }),
    );
    await browser.pause(500);

    // Masks are recomputed per width inside checkResponsive — opening the
    // bottom panel resizes the terminal above, and so does every resize.
    await checkResponsive("script-panel", ".terminal-container", ".modem-signals");
  });
});
