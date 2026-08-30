import { describe, it, expect, afterEach } from "vitest";
import { renderHook, act } from "@testing-library/react";
import useViewerMetrics, { FONT_SIZE_EVENT } from "../hooks/useViewerMetrics";
import { viewerFontSize, hexRowHeight } from "../layout";

function setTerminalFont(px: number | null) {
  if (px == null) {
    document.documentElement.style.removeProperty("--terminal-font-size");
  } else {
    document.documentElement.style.setProperty("--terminal-font-size", `${px}px`);
  }
}

afterEach(() => setTerminalFont(null));

/**
 * gh #237 — the toolbar's font-size stepper sat above the terminal, the hex pane
 * and the decoder pane but resized only the terminal. These pin the wiring that
 * makes the other two follow.
 */
describe("useViewerMetrics (gh #237)", () => {
  it("falls back to the default terminal size when nothing is published", () => {
    const { result } = renderHook(() => useViewerMetrics());
    expect(result.current.fontSize).toBe(viewerFontSize(14));
    expect(result.current.hexRow).toBe(hexRowHeight(viewerFontSize(14)));
  });

  it("reads the published terminal size", () => {
    setTerminalFont(20);
    const { result } = renderHook(() => useViewerMetrics());
    expect(result.current.fontSize).toBe(viewerFontSize(20));
  });

  it("re-reads when the stepper fires, without a remount", () => {
    setTerminalFont(14);
    const { result } = renderHook(() => useViewerMetrics());
    const before = result.current;

    act(() => {
      setTerminalFont(24);
      window.dispatchEvent(new Event(FONT_SIZE_EVENT));
    });

    expect(result.current.fontSize).toBeGreaterThan(before.fontSize);
    // The rows grow with the type — that is what keeps virtualisation aligned.
    expect(result.current.hexRow).toBeGreaterThan(before.hexRow);
    expect(result.current.decoderRow).toBeGreaterThan(before.decoderRow);
    expect(result.current.decoderFieldRow).toBeGreaterThan(before.decoderFieldRow);
  });

  it("ignores a malformed or missing value rather than rendering NaN", () => {
    document.documentElement.style.setProperty("--terminal-font-size", "not-a-size");
    const { result } = renderHook(() => useViewerMetrics());
    expect(Number.isFinite(result.current.fontSize)).toBe(true);
    expect(result.current.fontSize).toBe(viewerFontSize(14));
  });

  it("stops listening after unmount", () => {
    setTerminalFont(14);
    const { result, unmount } = renderHook(() => useViewerMetrics());
    const before = result.current.fontSize;
    unmount();
    act(() => {
      setTerminalFont(30);
      window.dispatchEvent(new Event(FONT_SIZE_EVENT));
    });
    expect(result.current.fontSize).toBe(before);
  });
});
