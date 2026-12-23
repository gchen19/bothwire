import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  PANE_MIN_WIDTH,
  SCRIPT_PANEL_DEFAULT_HEIGHT,
  viewerFontSize,
  hexRowHeight,
  decoderRowHeight,
  decoderFieldRowHeight,
} from "../layout";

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

/**
 * Viewer sizing (gh #237). The stepper used to move only the terminal; the hex
 * and decoder panes hard-coded their type. Now everything derives from the one
 * `font_size`, and these pin the two things that could go wrong: the defaults
 * changing, and the row heights drifting from the type they have to match.
 */
describe("layout constants: viewer sizing (gh #237)", () => {
  it("reproduces today's appearance at the default font size", () => {
    // 14px terminal is `AppSettings::default()`. Everything below is what the
    // stylesheet hard-coded before this change, so the default UI is untouched.
    const viewer = viewerFontSize(14);
    expect(viewer).toBe(12);
    expect(hexRowHeight(viewer)).toBe(20);
    expect(decoderRowHeight(viewer)).toBe(24);
    expect(decoderFieldRowHeight(viewer)).toBe(16);
  });

  it("scales the rows with the type, so virtualisation stays aligned", () => {
    // A row that stays 20px while its type grows makes the virtual list
    // mis-position every row past the first screen.
    const small = viewerFontSize(10);
    const large = viewerFontSize(24);
    expect(large).toBeGreaterThan(small);
    expect(hexRowHeight(large)).toBeGreaterThan(hexRowHeight(small));
    expect(decoderRowHeight(large)).toBeGreaterThan(decoderRowHeight(small));
    expect(decoderFieldRowHeight(large)).toBeGreaterThan(decoderFieldRowHeight(small));
  });

  it("never returns an unreadable or fractional size", () => {
    for (const px of [1, 6, 7, 8, 14, 33, 72]) {
      const viewer = viewerFontSize(px);
      expect(viewer).toBeGreaterThanOrEqual(8);
      expect(Number.isInteger(viewer)).toBe(true);
      // Fractional row heights land rows on half-pixels and blur the text.
      expect(Number.isInteger(hexRowHeight(viewer))).toBe(true);
      expect(Number.isInteger(decoderRowHeight(viewer))).toBe(true);
      expect(Number.isInteger(decoderFieldRowHeight(viewer))).toBe(true);
    }
  });

  it.each([
    [".hex-view", "--viewer-font-size"],
    [".decoder-pane", "--viewer-font-size"],
  ])("%s takes its font size from %s", (cls, token) => {
    const block = css.match(new RegExp(`^\\${cls}\\s*\\{[^}]*\\}`, "m"));
    expect(block, `${cls} rule not found`).not.toBeNull();
    expect(block![0]).toContain(`var(${token}`);
  });

  it(".hex-row height comes from the same variable the virtual list uses", () => {
    const block = css.match(/^\.hex-row\s*\{[^}]*\}/m);
    expect(block, ".hex-row rule not found").not.toBeNull();
    // Both height and line-height, or the text sits off-centre as it grows.
    expect(block![0]).toMatch(/height:\s*var\(--hex-row-height/);
    expect(block![0]).toMatch(/line-height:\s*var\(--hex-row-height/);
    // The fallback must be today's value, so a missing variable renders as before.
    expect(block![0]).toContain("var(--hex-row-height, 20px)");
  });
});

/**
 * Scroll areas inside a splitter pane must be bounded by the pane (gh #304).
 * Without these the area grows to its content, the pane clips it, and it can
 * never scroll — while the virtual list, reading that height as its viewport,
 * mounts every row. jsdom has no layout, so this pins the rules;
 * `pane-overflow.e2e.ts` measures the serial panes in the real app.
 */
describe("layout constants: bounded scroll areas (gh #304)", () => {
  it.each([
    [".right-panels", /min-height:\s*0;/],
    // `.resizable-splitter__pane` is a block box here, so `flex: 1` does nothing.
    [".router-log", /height:\s*100%;/],
  ])("%s cannot outgrow its pane", (cls, rule) => {
    const block = css.match(new RegExp(`^\\${cls}\\s*\\{[^}]*\\}`, "m"));
    expect(block, `${cls} rule not found`).not.toBeNull();
    expect(block![0]).toMatch(rule);
  });
});
