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
    const port = (process.env.BINATE_E2E_PORTS || "").split(",").filter(Boolean)[4];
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
});
