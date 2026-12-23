import { describe, it, expect } from "vitest";
import { fixedWindow, variableWindow } from "../virtualWindow";

describe("fixedWindow", () => {
  it("falls back to a full render when viewport height is unknown", () => {
    const w = fixedWindow(1000, 20, 500, 0, 20);
    expect(w).toEqual({ start: 0, end: 1000, padTop: 0, padBottom: 0 });
  });

  it("windows the top of the list with overscan below", () => {
    const w = fixedWindow(1000, 20, 0, 200, 20);
    expect(w.start).toBe(0);
    // 10 visible rows + 20 overscan
    expect(w.end).toBe(30);
    expect(w.padTop).toBe(0);
    expect(w.padBottom).toBe((1000 - 30) * 20);
  });

  it("windows the middle of the list with overscan on both sides", () => {
    const w = fixedWindow(1000, 20, 5000, 200, 20);
    expect(w.start).toBe(250 - 20);
    expect(w.end).toBe(260 + 20);
    expect(w.padTop).toBe(230 * 20);
    expect(w.padBottom).toBe((1000 - 280) * 20);
  });

  it("preserves total scroll height (spacers + mounted rows)", () => {
    const w = fixedWindow(1000, 20, 5000, 200, 20);
    expect(w.padTop + (w.end - w.start) * 20 + w.padBottom).toBe(1000 * 20);
  });

  it("clamps at the bottom of the list", () => {
    const w = fixedWindow(1000, 20, 19800, 200, 20);
    expect(w.end).toBe(1000);
    expect(w.padBottom).toBe(0);
    expect(w.start).toBe(Math.floor(19800 / 20) - 20);
  });

  it("renders everything when the list fits in the window", () => {
    const w = fixedWindow(5, 20, 0, 400, 20);
    expect(w).toEqual({ start: 0, end: 5, padTop: 0, padBottom: 0 });
  });

  it("handles an empty list", () => {
    const w = fixedWindow(0, 20, 0, 400, 20);
    expect(w).toEqual({ start: 0, end: 0, padTop: 0, padBottom: 0 });
  });
});

describe("variableWindow", () => {
  it("falls back to a full render when viewport height is unknown", () => {
    const w = variableWindow([24, 24, 24], 10, 0, 20);
    expect(w).toEqual({ start: 0, end: 3, padTop: 0, padBottom: 0 });
  });

  it("matches fixedWindow for uniform heights", () => {
    const heights = new Array<number>(500).fill(24);
    const v = variableWindow(heights, 2400, 240, 5);
    const f = fixedWindow(500, 24, 2400, 240, 5);
    expect(v).toEqual(f);
  });

  it("accounts for an expanded (taller) row inside the viewport", () => {
    // Rows of 24px except row 2, expanded to 224px.
    const heights = new Array<number>(10).fill(24);
    heights[2] = 224;
    const w = variableWindow(heights, 0, 100, 0);
    // Rows 0 (0-24), 1 (24-48) and 2 (48-272) cover the 100px viewport; row 3
    // starts at 272, below the fold.
    expect(w.start).toBe(0);
    expect(w.end).toBe(3);
    expect(w.padTop).toBe(0);
    const totalH = 9 * 24 + 224;
    expect(w.padBottom).toBe(totalH - 272);
  });

  it("offsets rows below an expanded row correctly", () => {
    const heights = new Array<number>(10).fill(24);
    heights[2] = 224; // offsets: 0,24,48,272,296,320,344,368,392,416 (total 440)
    const w = variableWindow(heights, 280, 96, 0);
    // Viewport 280..376: row 3 (272-296) overlaps the top, rows 4-7 follow;
    // row 8 starts at 392, below the fold.
    expect(w.start).toBe(3);
    expect(w.end).toBe(8);
    expect(w.padTop).toBe(272);
    expect(w.padBottom).toBe(440 - 392);
  });

  it("preserves total scroll height with arbitrary heights", () => {
    const heights = [24, 24, 120, 24, 56, 24, 24, 300, 24, 24, 24, 88];
    const totalH = heights.reduce((a, b) => a + b, 0);
    for (const scrollTop of [0, 50, 200, totalH - 100]) {
      const w = variableWindow(heights, scrollTop, 100, 2);
      const mounted = heights
        .slice(w.start, w.end)
        .reduce((a, b) => a + b, 0);
      expect(w.padTop + mounted + w.padBottom).toBe(totalH);
      expect(w.start).toBeGreaterThanOrEqual(0);
      expect(w.end).toBeLessThanOrEqual(heights.length);
      expect(w.start).toBeLessThanOrEqual(w.end);
    }
  });

  it("applies overscan around the visible range", () => {
    const heights = new Array<number>(100).fill(10);
    const noOverscan = variableWindow(heights, 500, 100, 0);
    const overscan = variableWindow(heights, 500, 100, 7);
    expect(overscan.start).toBe(noOverscan.start - 7);
    expect(overscan.end).toBe(noOverscan.end + 7);
  });

  it("handles an empty list", () => {
    const w = variableWindow([], 0, 400, 20);
    expect(w).toEqual({ start: 0, end: 0, padTop: 0, padBottom: 0 });
  });
});
