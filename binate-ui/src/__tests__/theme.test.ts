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
      expect(xtermTheme()).toEqual({
        background: "#1e1e1e",
        foreground: "#f0f0f0",
        cursor: "#f0f0f0",
        selectionBackground: "#264f78",
      });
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
