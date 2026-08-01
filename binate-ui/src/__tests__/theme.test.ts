import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import {
  THEME_EVENT,
  readToken,
  xtermTheme,
  resolveTheme,
  applyTheme,
} from "../theme";

// jsdom doesn't implement matchMedia; install a stub returning the given match.
function stubPrefersLight(matches: boolean) {
  (window as unknown as { matchMedia: unknown }).matchMedia = () =>
    ({ matches } as MediaQueryList);
}

/** The 16 ANSI keys an xterm ITheme is expected to carry. */
const ANSI_KEYS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

describe("theme", () => {
  beforeEach(() => {
    delete document.documentElement.dataset.theme;
  });

  afterEach(() => {
    vi.restoreAllMocks();
    delete (window as unknown as { matchMedia?: unknown }).matchMedia;
    delete document.documentElement.dataset.theme;
  });

  describe("readToken", () => {
    it("falls back when the token is unset (no stylesheet in jsdom)", () => {
      expect(readToken("--nonexistent-token", "#abcdef")).toBe("#abcdef");
    });

    it("returns the inline custom property when present", () => {
      document.documentElement.style.setProperty("--probe-token", "#123456");
      expect(readToken("--probe-token", "#000000")).toBe("#123456");
      document.documentElement.style.removeProperty("--probe-token");
    });
  });

  describe("xtermTheme", () => {
    it("uses the dark fallbacks when tokens are unresolved", () => {
      expect(xtermTheme()).toMatchObject({
        background: "#1e1e1e",
        foreground: "#f0f0f0",
        cursor: "#f0f0f0",
        selectionBackground: "#264f78",
      });
    });

    // gh #180 — the canvas colors alone were never enough: colored device
    // output went through xterm's own dark-tuned defaults.
    it("carries the full 16-colour ANSI palette", () => {
      const theme = xtermTheme() as Record<string, string>;
      for (const key of ANSI_KEYS) {
        expect(theme[key], `missing ANSI entry: ${key}`).toMatch(/^#[0-9a-f]{6}$/i);
      }
    });

    it("re-reads the ANSI entries from tokens, so it follows the theme", () => {
      document.documentElement.style.setProperty("--ansi-red", "#123456");
      try {
        expect((xtermTheme() as Record<string, string>).red).toBe("#123456");
      } finally {
        document.documentElement.style.removeProperty("--ansi-red");
      }
    });
  });

  describe("resolveTheme", () => {
    it("passes dark/light through unchanged", () => {
      expect(resolveTheme("dark")).toBe("dark");
      expect(resolveTheme("light")).toBe("light");
    });

    it("maps system to the OS preference", () => {
      stubPrefersLight(true);
      expect(resolveTheme("system")).toBe("light");
    });

    it("defaults unknown/undefined to dark", () => {
      stubPrefersLight(false);
      expect(resolveTheme(undefined)).toBe("dark");
      expect(resolveTheme("nonsense")).toBe("dark");
    });
  });

  describe("applyTheme", () => {
    it("sets data-theme and broadcasts the change event", () => {
      const handler = vi.fn();
      window.addEventListener(THEME_EVENT, handler);
      const resolved = applyTheme("light");
      expect(resolved).toBe("light");
      expect(document.documentElement.dataset.theme).toBe("light");
      expect(handler).toHaveBeenCalledOnce();
      window.removeEventListener(THEME_EVENT, handler);
    });

    it("resolves system before applying", () => {
      stubPrefersLight(false);
      expect(applyTheme("system")).toBe("dark");
      expect(document.documentElement.dataset.theme).toBe("dark");
    });
  });
});
