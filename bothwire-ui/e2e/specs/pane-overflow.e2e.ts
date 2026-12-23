// Pane-overflow specs (gh #235).
//
// The decoder pane's toolbar was wider than the pane that holds it, so at the
// 1400px capture width the Search input ran off the right edge of the window —
// visible in the committed hex-decoder baseline, clipped mid-control.
//
// A visual baseline can *show* that, but it cannot say it: a screenshot that
// happens to match is silent about whether a control is half off-screen, and a
// baseline captured at one width says nothing about any other. So this measures
// geometry directly — every toolbar control's box must sit inside its pane's
// box — and does it at several widths, including the narrowest the splitter can
// produce.
//
// Runs on Linux only, like the visual suite: it needs the serial pane layout,
// and the Windows job has no virtual COM pair reserved for it.
import assert from "node:assert";
import { browser, $ } from "@wdio/globals";

const suite = process.platform === "win32" ? describe.skip : describe;

/** Widths worth checking: CI's capture width, a laptop, and a narrow window. */
const WIDTHS = [1400, 1280, 1024];

type Box = { left: number; right: number; top: number; bottom: number };

async function boxOf(selector: string): Promise<Box> {
  const el = await $(selector);
  await el.waitForExist({ timeout: 10_000 });
  const { x, y } = await el.getLocation();
  const { width, height } = await el.getSize();
  return { left: x, right: x + width, top: y, bottom: y + height };
}

async function tap(selector: string) {
  const el = await $(selector);
  await el.waitForClickable({ timeout: 15_000 });
  await el.click();
}

/**
 * Assert `child` is horizontally inside `parent`.
 *
 * One pixel of slack for sub-pixel layout rounding — a real clip is tens of
 * pixels (the Search box overhung by ~26px), so this cannot hide one.
 */
function assertContained(label: string, child: Box, parent: Box, width: number) {
  const overhangRight = Math.round(child.right - parent.right);
  const overhangLeft = Math.round(parent.left - child.left);
  assert.ok(
    overhangRight <= 1,
    `at ${width}px, ${label} overflows its pane by ${overhangRight}px on the right ` +
      `(control ends at ${Math.round(child.right)}, pane at ${Math.round(parent.right)})`,
  );
  assert.ok(
    overhangLeft <= 1,
    `at ${width}px, ${label} overflows its pane by ${overhangLeft}px on the left`,
  );
}

suite("pane toolbars stay inside their panes (gh #235)", () => {
  before(async () => {
    await browser.setWindowRect(null, null, WIDTHS[0], 900);
    // A live serial session is what puts the hex and decoder panes on screen.
    // Index 4 of the pty pool belongs to this spec — the app opens a port
    // exclusively and leaves termios state behind, so two specs sharing an
    // index break each other's connect. See the registry in scripts/e2e.sh.
    await tap('button[title="New Connection"]');
    await tap('[data-testid="tab-serial"]');
    const port = (process.env.BOTHWIRE_E2E_PORTS || "").split(",").filter(Boolean)[4];
    if (port) {
      const sel = await $('[data-testid="serial-port-select"]');
      await sel.waitForExist({ timeout: 10_000 });
      await sel.selectByAttribute("value", port);
    }
    await tap('[data-testid="connect-btn"]');

    await tap('[data-testid="hex-view-toggle"]');
    await tap('[data-testid="decoder-toggle"]');
    await $('[data-testid="hex-view"]').then((el) => el.waitForExist({ timeout: 10_000 }));
    await $('[data-testid="decoder-pane"]').then((el) => el.waitForExist({ timeout: 10_000 }));
  });

  for (const width of WIDTHS) {
    it(`keeps every decoder + hex control inside its pane at ${width}px`, async () => {
      await browser.setWindowRect(null, null, width, 900);
      await browser.pause(400); // let the flex layout settle

      const decoderPane = await boxOf('[data-testid="decoder-pane"]');
      for (const [label, sel] of [
        ["the decoder selector", '[data-testid="decoder-selector"]'],
        ["the decoder search box", '[data-testid="decoder-search"]'],
      ] as const) {
        assertContained(label, await boxOf(sel), decoderPane, width);
      }

      const hexPane = await boxOf('[data-testid="hex-view"]');
      assertContained(
        "the hex auto-scroll button",
        await boxOf('[data-testid="hex-autoscroll-toggle"]'),
        hexPane,
        width,
      );
    });
  }

  // The other half of the acceptance criteria: the splitter must not be able to
  // drag a pane into overflow either. `--pane-min-width` (mirrored by
  // `PANE_MIN_WIDTH`, which bounds the drag) is what stops it.
  //
  // The handle is scoped to `.right-panels` on purpose — the script panel has a
  // splitter too, and an unscoped `[data-testid="splitter-handle"]` grabs
  // whichever comes first in the DOM. An earlier draft of this test looked for a
  // testid that does not exist and returned early, so it passed against the
  // *unfixed* stylesheet: a green no-op, which is worse than no test.
  it("clips nothing when the hex/decoder splitter is dragged to either extreme", async () => {
    await browser.setWindowRect(null, null, 1400, 900);
    await browser.pause(300);

    const handle = await $('.right-panels [data-testid="splitter-handle"]');
    await handle.waitForExist({ timeout: 10_000 });

    // Offsets computed from the live layout, not guessed: `dragAndDrop` moves
    // the pointer by a *relative* amount, and a fixed ±1400 puts it outside the
    // viewport ("move target out of bounds"). Aim just inside each end of the
    // panel row, which is far enough to hit the `--pane-min-width` clamp.
    const row = await boxOf(".right-panels");
    const handleBox = await boxOf('.right-panels [data-testid="splitter-handle"]');
    const handleMid = (handleBox.left + handleBox.right) / 2;
    const toLeftEnd = Math.round(row.left + 4 - handleMid);
    const toRightEnd = Math.round(row.right - 4 - handleMid);

    for (const dx of [toLeftEnd, toRightEnd]) {
      await handle.dragAndDrop({ x: dx, y: 0 });
      await browser.pause(400);

      const decoderPane = await boxOf('[data-testid="decoder-pane"]');
      for (const [label, sel] of [
        ["the decoder selector", '[data-testid="decoder-selector"]'],
        ["the decoder search box", '[data-testid="decoder-search"]'],
      ] as const) {
        assertContained(`${label} (splitter dragged ${dx}px)`, await boxOf(sel), decoderPane, 1400);
      }
      const hexPane = await boxOf('[data-testid="hex-view"]');
      assertContained(
        `the hex auto-scroll button (splitter dragged ${dx}px)`,
        await boxOf('[data-testid="hex-autoscroll-toggle"]'),
        hexPane,
        1400,
      );
    }
  });

  // ── Vertical containment (gh #304) ─────────────────────────────────────────
  //
  // Everything above measures width. This is the same question asked of height,
  // and it has to be asked with *data in the pane*: `.right-panels` had the
  // default `min-height: auto` inside a flex column, so it grew to the height of
  // every hex row and the pane clipped it. The hex view then never scrolled,
  // never showed new data, lost its footer, and — because the virtual list reads
  // the scroll area's height as its viewport — mounted every row it had, which
  // took the webview to a few frames per second at 115200 baud.
  //
  // None of that is visible with a handful of rows, which is all a silent pty
  // ever gives this spec. So transmit enough to overflow: TX rows land in the
  // hex pane exactly as RX rows do.
  it("keeps the hex pane scrollable and virtualised once it has more rows than fit", async () => {
    await browser.setWindowRect(null, null, 1400, 900);
    const ROWS = 256;
    const sent = (await browser.executeAsync(
      `var done = arguments[arguments.length - 1];
       window.__TAURI_INTERNALS__.invoke("send_data", { data: new Array(${ROWS * 16} + 1).join("U") })
         .then(function () { done("ok"); }, function (e) { done(String(e)); });`,
    )) as string;
    assert.strictEqual(sent, "ok", `send_data failed: ${sent}`);

    const measure = () =>
      browser.execute(
        `var c = document.querySelector('[data-testid="hex-view-content"]');
         var rows = c.getElementsByClassName("hex-row");
         var last = rows[rows.length - 1];
         var footer = document.querySelector(".hex-view-footer");
         return {
           client: c.clientHeight, scroll: c.scrollHeight, win: window.innerHeight,
           mounted: rows.length,
           lastOffset: last ? last.children[1].textContent : "",
           lastTop: last ? last.getBoundingClientRect().top : -1,
           paneBottom: c.getBoundingClientRect().bottom,
           footerBottom: footer ? footer.getBoundingClientRect().bottom : -1
         };`,
      ) as Promise<{
        client: number; scroll: number; win: number; mounted: number;
        lastOffset: string; lastTop: number; paneBottom: number; footerBottom: number;
      }>;

    // The pane polls every 200 ms; wait until the last transmitted row is in.
    const lastRow = ((ROWS - 1) * 16).toString(16).toUpperCase().padStart(8, "0");
    await browser.waitUntil(async () => (await measure()).scroll >= ROWS * 16, {
      timeout: 10_000,
      timeoutMsg: "the hex pane never received the transmitted rows",
    });
    await browser.pause(500); // one more poll + the auto-scroll's re-render
    const m = await measure();

    assert.ok(
      m.client < m.win,
      `the hex scroll area is ${m.client}px tall in a ${m.win}px window — it has grown to its ` +
        `content instead of scrolling (an ancestor is missing min-height: 0)`,
    );
    assert.ok(m.scroll > m.client, `expected ${ROWS} rows to overflow a ${m.client}px scroll area`);
    assert.ok(
      m.mounted < ROWS,
      `${m.mounted} hex rows are mounted for ${ROWS} rows of data — the virtual list is not windowing`,
    );
    assert.strictEqual(m.lastOffset, lastRow, "auto-scroll did not bring the newest row into the list");
    assert.ok(
      m.lastTop < m.paneBottom && m.paneBottom <= m.win,
      `the newest row is at y=${Math.round(m.lastTop)} but the pane ends at ${Math.round(m.paneBottom)} ` +
        `in a ${m.win}px window — it is not on screen`,
    );
    assert.ok(
      m.footerBottom > 0 && m.footerBottom <= m.win,
      `the hex pane's footer ends at y=${Math.round(m.footerBottom)}, outside the ${m.win}px window`,
    );
  });

  // ── The top toolbar (gh #239) ──────────────────────────────────────────────
  //
  // Same argument as the panes, one level up. `flex-wrap: wrap` was the whole
  // of the toolbar's responsive behaviour, so at 1400px the line-ending select
  // dropped onto a second row of chrome — which the committed baseline shows and
  // cannot state. Now the row sheds by tier and never wraps, and the two claims
  // that makes are measurable: one row, and nothing cut off the end.

  /** Toolbar widths worth checking, from a big monitor down to a narrow window. */
  const TOOLBAR_WIDTHS = [1920, 1400, 1200, 1024, 900];

  /** Height of a single row of 11px toolbar controls plus the bar's padding. */
  const ONE_ROW_MAX_HEIGHT = 40;

  for (const width of TOOLBAR_WIDTHS) {
    it(`keeps the session toolbar on one row with nothing clipped at ${width}px`, async () => {
      await browser.setWindowRect(null, null, width, 900);
      await browser.pause(400);

      const metrics = await browser.execute(() => {
        const el = document.querySelector(".toolbar") as HTMLElement | null;
        if (!el) return null;
        return {
          scrollWidth: el.scrollWidth,
          clientWidth: el.clientWidth,
          height: el.getBoundingClientRect().height,
        };
      });
      assert.ok(metrics, "expected a .toolbar to be on screen");

      // A second row is the defect this issue is named for. With `nowrap` this
      // can only fail if someone reinstates wrapping, which is the point.
      assert.ok(
        metrics.height <= ONE_ROW_MAX_HEIGHT,
        `at ${width}px the toolbar is ${Math.round(metrics.height)}px tall — ` +
          `more than one row (max ${ONE_ROW_MAX_HEIGHT}px)`,
      );

      // `overflow: hidden` means a toolbar too wide for the window clips
      // silently rather than wrapping. That is the failure the density ladder
      // exists to prevent, and the only way to see it is to measure.
      const overflow = metrics.scrollWidth - metrics.clientWidth;
      assert.ok(
        overflow <= 1,
        `at ${width}px the toolbar needs ${metrics.scrollWidth}px but has ` +
          `${metrics.clientWidth}px — ${overflow}px of controls are clipped. ` +
          `A tier needs to shed earlier (see TOOLBAR_* in src/layout.ts).`,
      );
    });
  }

  it("keeps the controls the ladder sheds reachable in the overflow", async () => {
    // Below TOOLBAR_CONDENSED_WIDTH, Send File and Transfer leave the row. If
    // they left the DOM instead, the toolbar would still measure clean at every
    // width above and the app would simply have lost two features.
    await browser.setWindowRect(null, null, 900, 900);
    await browser.pause(400);

    const inRow = await $('[data-testid="send-file-btn"]');
    assert.ok(
      !(await inRow.isExisting()),
      "expected Send File to have left the toolbar row at 900px",
    );

    // Reachable means clickable, not present: this once checked only that the
    // controls existed, and passed while the toolbar clipped the whole menu
    // (gh #359). Hit-tested here rather than with `isClickable()`, which scrolls
    // the control into view first — even inside a container nobody can scroll.
    await tap('[data-testid="toolbar-overflow"]');
    for (const id of ["send-file-btn", "transfer-btn", "line-ending-select", "log-format-select"]) {
      await $(`[data-testid="${id}"]`).then((el) => el.waitForExist({ timeout: 5_000 }));
      const topmost = await browser.execute((testId) => {
        const el = document.querySelector(`[data-testid="${testId}"]`)!;
        const r = el.getBoundingClientRect();
        const hit = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        return el.contains(hit);
      }, id);
      assert.ok(topmost, `[data-testid="${id}"] is in the overflow but cannot be clicked there`);
    }
  });
});
