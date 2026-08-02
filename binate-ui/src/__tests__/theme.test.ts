import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import {
  THEME_EVENT,
  THEMES,
  readToken,
  xtermTheme,
  resolveMode,
  resolveAppearance,
  resolveTheme,
  applyTheme,
  themesFor,
  findTheme,
  themePrefsOf,
  sameThemePrefs,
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

  describe("mode resolution", () => {
    it("passes explicit modes through", () => {
      expect(resolveMode({ mode: "dark" })).toBe("dark");
      expect(resolveMode({ mode: "light" })).toBe("light");
      expect(resolveMode({ mode: "system" })).toBe("system");
    });

    it("falls back to the legacy `theme` field on pre-#181 settings", () => {
      expect(resolveMode({ theme: "system" })).toBe("system");
      expect(resolveMode({ theme: "light" })).toBe("light");
    });

    it("prefers `mode` when both are present", () => {
      expect(resolveMode({ mode: "light", theme: "dark" })).toBe("light");
    });

    it("defaults nonsense and absence to dark", () => {
      expect(resolveMode(undefined)).toBe("dark");
      expect(resolveMode({})).toBe("dark");
      expect(resolveMode({ mode: "solarized" })).toBe("dark");
    });
  });

  describe("appearance resolution", () => {
    it("maps system to the OS preference", () => {
      stubPrefersLight(true);
      expect(resolveAppearance({ mode: "system" })).toBe("light");
      stubPrefersLight(false);
      expect(resolveAppearance({ mode: "system" })).toBe("dark");
    });

    it("ignores the OS when a mode is pinned", () => {
      stubPrefersLight(true);
      expect(resolveAppearance({ mode: "dark" })).toBe("dark");
    });

    it("defaults to dark when the platform cannot report", () => {
      expect(resolveAppearance({ mode: "system" })).toBe("dark");
    });
  });

  describe("resolveTheme", () => {
    it("picks the named theme for the resolved appearance", () => {
      expect(resolveTheme({ mode: "light", theme_light: "light" }).name).toBe("light");
      expect(resolveTheme({ mode: "dark", theme_dark: "dark" }).name).toBe("dark");
    });

    it("uses the appearance default when no name is stored", () => {
      expect(resolveTheme({ mode: "light" }).name).toBe("light");
      expect(resolveTheme({ mode: "dark" }).name).toBe("dark");
    });

    it("system picks the chosen theme for each appearance, not a hardcoded pair", () => {
      // The point of splitting mode from theme (gh #181): "system" means
      // *my* light theme by day and *my* dark theme at night.
      THEMES.push({ name: "midnight", label: "Midnight", appearance: "dark" });
      try {
        const prefs = { mode: "system", theme_dark: "midnight", theme_light: "light" };
        stubPrefersLight(false);
        expect(resolveTheme(prefs).name).toBe("midnight");
        stubPrefersLight(true);
        expect(resolveTheme(prefs).name).toBe("light");
      } finally {
        THEMES.pop();
      }
    });

    it("adopts a newly registered theme with no resolver changes", () => {
      // Registry entry + CSS block is the whole contract for adding a theme.
      THEMES.push({ name: "solarized-light", label: "Solarized Light", appearance: "light" });
      try {
        expect(resolveTheme({ mode: "light", theme_light: "solarized-light" }).name).toBe(
          "solarized-light"
        );
        expect(themesFor("light").map((t) => t.name)).toContain("solarized-light");
      } finally {
        THEMES.pop();
      }
    });

    it("warns and falls back on an unknown theme name instead of silently going dark", () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const theme = resolveTheme({ mode: "light", theme_light: "no-such-theme" });
      expect(theme.name).toBe("light");
      expect(warn).toHaveBeenCalledWith(expect.stringContaining("no-such-theme"));
    });

    it("warns and falls back when a theme is used for the wrong appearance", () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const theme = resolveTheme({ mode: "light", theme_light: "dark" });
      expect(theme.name).toBe("light");
      expect(warn).toHaveBeenCalledWith(expect.stringContaining("dark"));
    });
  });

  describe("registry", () => {
    it("offers at least one theme per appearance", () => {
      expect(themesFor("dark").length).toBeGreaterThan(0);
      expect(themesFor("light").length).toBeGreaterThan(0);
    });

    it("has unique names, since the name is the data-theme value", () => {
      const names = THEMES.map((t) => t.name);
      expect(new Set(names).size).toBe(names.length);
    });

    it("looks themes up by name", () => {
      expect(findTheme("light")?.appearance).toBe("light");
      expect(findTheme("nope")).toBeUndefined();
    });
  });

  describe("themePrefsOf / sameThemePrefs", () => {
    it("extracts only the theme fields", () => {
      expect(
        themePrefsOf({ mode: "system", theme_light: "light", theme_dark: "dark", theme: "system" })
      ).toEqual({
        mode: "system",
        theme_light: "light",
        theme_dark: "dark",
        theme: "system",
      });
    });

    it("compares by value so unrelated settings saves do not re-apply the theme", () => {
      expect(sameThemePrefs({ mode: "dark" }, { mode: "dark" })).toBe(true);
      expect(sameThemePrefs({ mode: "dark" }, { mode: "light" })).toBe(false);
      expect(sameThemePrefs(undefined, undefined)).toBe(true);
    });
  });

  describe("applyTheme", () => {
    it("writes the theme name to data-theme and broadcasts", () => {
      const handler = vi.fn();
      window.addEventListener(THEME_EVENT, handler);
      const applied = applyTheme({ mode: "light", theme_light: "light" });
      expect(applied.name).toBe("light");
      expect(document.documentElement.dataset.theme).toBe("light");
      expect(handler).toHaveBeenCalledOnce();
      window.removeEventListener(THEME_EVENT, handler);
    });

    it("resolves system before applying", () => {
      stubPrefersLight(false);
      expect(applyTheme({ mode: "system" }).name).toBe("dark");
      expect(document.documentElement.dataset.theme).toBe("dark");
    });

    it("still honours a pre-#181 settings file", () => {
      stubPrefersLight(true);
      expect(applyTheme({ theme: "system" }).name).toBe("light");
      expect(document.documentElement.dataset.theme).toBe("light");
    });
  });
});
