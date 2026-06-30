// Theme plumbing (gh #104). The palette itself lives in styles.css as CSS
// custom properties (a `:root` dark set + a `:root[data-theme="light"]`
// override). Most of the UI is styled purely through `var(--token)` and so
// re-themes for free. The few places that need a *concrete* color value at
// runtime — the xterm canvas theme, the hex byte palette, the decoder color
// map — read the tokens here via getComputedStyle and re-read on theme change.

export const THEME_EVENT = "binate-theme";

export type ResolvedTheme = "dark" | "light";

/**
 * Read a CSS custom property off the document root, trimmed. `fallback` covers
 * environments where the stylesheet isn't loaded (jsdom in unit tests) so the
 * returned color still matches the dark-theme default.
 */
export function readToken(name: string, fallback: string): string {
  if (typeof document === "undefined" || typeof getComputedStyle !== "function") {
    return fallback;
  }
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** xterm ITheme built from the current `--terminal-*` tokens. */
export function xtermTheme() {
  return {
    background: readToken("--terminal-bg", "#1e1e1e"),
    foreground: readToken("--terminal-fg", "#f0f0f0"),
    cursor: readToken("--terminal-cursor", "#f0f0f0"),
    selectionBackground: readToken("--terminal-selection", "#264f78"),
  };
}

/** Resolve a stored theme setting to the concrete theme actually applied. */
export function resolveTheme(setting: string | undefined): ResolvedTheme {
  if (setting === "light") return "light";
  if (setting === "dark") return "dark";
  // "system" (or anything unknown) follows the OS preference, defaulting to
  // dark when the platform can't report one.
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  return "dark";
}

/**
 * Apply the resolved theme to `<html data-theme>` and broadcast THEME_EVENT so
 * the runtime-color consumers (xterm/hex/decoder) re-read their tokens. Returns
 * the concrete theme that was applied.
 */
export function applyTheme(setting: string | undefined): ResolvedTheme {
  const resolved = resolveTheme(setting);
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = resolved;
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new Event(THEME_EVENT));
  }
  return resolved;
}
