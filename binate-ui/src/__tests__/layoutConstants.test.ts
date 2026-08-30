import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { PANE_MIN_WIDTH, SCRIPT_PANEL_DEFAULT_HEIGHT } from "../layout";

const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");

/**
 * The hex/decoder pane minimum is enforced twice — by `ResizableSplitter`'s
 * drag limits in TypeScript, and by the panes' own `min-width` in CSS. They
 * have to agree: a splitter that can drag a pane below the CSS floor makes the
 * pane overflow its wrapper instead of stopping, which is one of the ways
 * gh #235's clipping showed up. Nothing else notices if they drift.
 */
describe("layout constants: pane minimum (gh #235)", () => {
  it("styles.css publishes --pane-min-width", () => {
    expect(css).toMatch(/--pane-min-width:\s*\d+px/);
  });

  it("--pane-min-width equals PANE_MIN_WIDTH", () => {
    const m = css.match(/--pane-min-width:\s*(\d+)px/);
    expect(m, "--pane-min-width not found in styles.css").not.toBeNull();
    expect(Number(m![1])).toBe(PANE_MIN_WIDTH);
  });

  it.each(["hex-view", "decoder-pane"])(
    ".%s takes its min-width from the token rather than a literal",
    (cls) => {
      // Anchored at the start of a line: `.decoder-pane` also appears in the
      // compound rule `.right-panels .hex-view + .decoder-pane`, which sets
      // only a border and would match first.
      const block = css.match(new RegExp(`^\\.${cls}\\s*\\{[^}]*\\}`, "m"));
      expect(block, `.${cls} rule not found`).not.toBeNull();
      expect(block![0]).toMatch(/min-width:\s*var\(--pane-min-width\)/);
      // The backstop: a control added later must not be able to paint outside.
      expect(block![0]).toMatch(/overflow:\s*hidden/);
    },
  );

  it("is wide enough for the decoder toolbar's own floor", () => {
    // 8+8 padding, 14 icon, 6 gap, ~40 collapsed select, 6 gap, 56 search min.
    // Not a precise layout model — a floor, so shrinking the constant without
    // re-checking the toolbar fails here rather than in a screenshot.
    expect(PANE_MIN_WIDTH).toBeGreaterThanOrEqual(140);
  });
});

/**
 * The script panel's default height moved from CSS into the splitter (gh #238).
 * Left unset, a controlled splitter means "no size" and halves the area — which
 * is what happened, at 13.5% of the screen, before this constant existed.
 */
describe("layout constants: script panel default height (gh #238)", () => {
  it("matches the height the stylesheet used to hard-code", () => {
    // `[^}]*` greedily ran past `height: 260px` and matched `min-height: 100px`
    // instead — anchor on the line start so it reads the property it means.
    const m = css.match(/^\.script-panel-wrap\s*\{[^}]*?\n\s*height:\s*(\d+)px/m);
    expect(m, ".script-panel-wrap height not found in styles.css").not.toBeNull();
    expect(Number(m![1])).toBe(SCRIPT_PANEL_DEFAULT_HEIGHT);
  });
});
