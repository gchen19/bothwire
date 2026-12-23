// Theme plumbing (gh #104, #180, #181). The palettes themselves live in
// styles.css as CSS custom properties: a `:root` base set plus one
// `:root[data-theme="<name>"]` override block per additional theme. Most of the
// UI is styled purely through `var(--token)` and so re-themes for free. The few
// places that need a *concrete* color value at runtime — the xterm canvas, the
// hex byte palette, the decoder color map — read the tokens here via
// getComputedStyle and re-read on theme change.
//
// Structure (gh #181): "system" is a *mode*, not a theme. A mode says how to
// pick an appearance (follow the OS, or force light/dark); the appearance then
// selects one of the *named* themes registered below. Adding a theme is one CSS
// block plus one THEMES entry — no resolver changes.

export const THEME_EVENT = "bothwire-theme";

/** Light or dark — what a theme looks like, and what "system" resolves to. */
export type Appearance = "dark" | "light";

/** How the appearance is chosen. */
export type ThemeMode = "system" | "light" | "dark";

export interface ThemeDefinition {
  /** Value written to `<html data-theme>`; matches the CSS block selector. */
  name: string;
  /** Human-readable label for the Settings pickers. */
  label: string;
  appearance: Appearance;
}

/**
 * Every theme the app can apply.
 *
 * To add one: append an entry here and add a matching
 * `:root[data-theme="<name>"] { … }` block to styles.css defining the full
 * token set. `themeTokens.test.ts` fails the build if a block is missing tokens
 * the base set defines, so a half-finished theme cannot ship.
 *
 * The base `:root` block *is* the dark theme, which is why "dark" needs no
 * override block of its own.
 */
export const THEMES: ThemeDefinition[] = [
  { name: "dark", label: "Dark", appearance: "dark" },
  { name: "light", label: "Light", appearance: "light" },
];

/** Themes available for a given appearance — drives the Settings pickers. */
export function themesFor(appearance: Appearance): ThemeDefinition[] {
  return THEMES.filter((t) => t.appearance === appearance);
}

export function findTheme(name: string | undefined): ThemeDefinition | undefined {
  return THEMES.find((t) => t.name === name);
}

/** Fallback when a stored theme name isn't usable. */
export function defaultThemeFor(appearance: Appearance): ThemeDefinition {
  // THEMES always carries one of each, but don't take down the whole UI over a
  // bad settings file.
  return themesFor(appearance)[0] ?? THEMES[0];
}

/**
 * The theme-related slice of AppSettings. Every field is optional: pre-#181
 * settings files and partial payloads are normal inputs here.
 */
export interface ThemePreferences {
  mode?: string;
  theme_light?: string;
  theme_dark?: string;
  /** Legacy pre-#181 field: "system" | "light" | "dark". */
  theme?: string;
}

/** Pick just the theme fields out of a settings payload. */
export function themePrefsOf(settings: ThemePreferences): ThemePreferences {
  return {
    mode: settings.mode,
    theme_light: settings.theme_light,
    theme_dark: settings.theme_dark,
    theme: settings.theme,
  };
}

/** Value equality, so a settings save that didn't touch the theme doesn't
 *  re-apply it and churn every runtime-color consumer. */
export function sameThemePrefs(
  a: ThemePreferences | undefined,
  b: ThemePreferences | undefined
): boolean {
  return (
    a?.mode === b?.mode &&
    a?.theme_light === b?.theme_light &&
    a?.theme_dark === b?.theme_dark &&
    a?.theme === b?.theme
  );
}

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

/**
 * xterm ITheme built from the current `--terminal-*` and `--ansi-*` tokens.
 *
 * The 16 ANSI entries matter as much as the canvas colors: without them xterm
 * keeps its dark-tuned defaults, so any device output using color — colored
 * firmware logs, `ls` over SSH, decoder highlights — renders at very low
 * contrast once the canvas goes white (gh #180). Fallbacks are the dark values,
 * matching `readToken`'s contract for stylesheet-less environments.
 */
export function xtermTheme() {
  return {
    background: readToken("--terminal-bg", "#1e1e1e"),
    foreground: readToken("--terminal-fg", "#f0f0f0"),
    cursor: readToken("--terminal-cursor", "#f0f0f0"),
    selectionBackground: readToken("--terminal-selection", "#264f78"),

    black: readToken("--ansi-black", "#000000"),
    red: readToken("--ansi-red", "#cd3131"),
    green: readToken("--ansi-green", "#0dbc79"),
    yellow: readToken("--ansi-yellow", "#e5e510"),
    blue: readToken("--ansi-blue", "#2472c8"),
    magenta: readToken("--ansi-magenta", "#bc3fbc"),
    cyan: readToken("--ansi-cyan", "#11a8cd"),
    white: readToken("--ansi-white", "#e5e5e5"),
    brightBlack: readToken("--ansi-bright-black", "#666666"),
    brightRed: readToken("--ansi-bright-red", "#f14c4c"),
    brightGreen: readToken("--ansi-bright-green", "#23d18b"),
    brightYellow: readToken("--ansi-bright-yellow", "#f5f543"),
    brightBlue: readToken("--ansi-bright-blue", "#3b8eea"),
    brightMagenta: readToken("--ansi-bright-magenta", "#d670d6"),
    brightCyan: readToken("--ansi-bright-cyan", "#29b8db"),
    brightWhite: readToken("--ansi-bright-white", "#ffffff"),
  };
}

/** Normalise a stored mode, tolerating the legacy single `theme` field. */
export function resolveMode(prefs: ThemePreferences | undefined): ThemeMode {
  const raw = prefs?.mode ?? prefs?.theme;
  return raw === "system" || raw === "light" || raw === "dark" ? raw : "dark";
}

/** Which appearance the mode resolves to right now. */
export function resolveAppearance(prefs: ThemePreferences | undefined): Appearance {
  const mode = resolveMode(prefs);
  if (mode !== "system") return mode;
  // "system" follows the OS, defaulting to dark when the platform can't report.
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  return "dark";
}

/**
 * The theme that should be applied for these preferences.
 *
 * An unknown name falls back to the default for that appearance *and warns* —
 * silently rendering dark is how a typo (or a theme removed from the registry)
 * used to disappear without trace (gh #181).
 */
export function resolveTheme(prefs: ThemePreferences | undefined): ThemeDefinition {
  const appearance = resolveAppearance(prefs);
  const requested = appearance === "light" ? prefs?.theme_light : prefs?.theme_dark;
  if (requested === undefined) return defaultThemeFor(appearance);

  const found = findTheme(requested);
  if (!found) {
    console.warn(
      `[theme] unknown theme "${requested}" — falling back to the default ${appearance} theme`
    );
    return defaultThemeFor(appearance);
  }
  if (found.appearance !== appearance) {
    // e.g. theme_light set to a dark theme. Applying it would fight
    // color-scheme and the OS preference; fall back instead.
    console.warn(
      `[theme] "${requested}" is a ${found.appearance} theme but was selected for the ${appearance} slot — falling back`
    );
    return defaultThemeFor(appearance);
  }
  return found;
}

/**
 * Apply the resolved theme to `<html data-theme>` and broadcast THEME_EVENT so
 * the runtime-color consumers (xterm/hex/decoder) re-read their tokens. Returns
 * the theme that was applied.
 */
export function applyTheme(prefs: ThemePreferences | undefined): ThemeDefinition {
  const theme = resolveTheme(prefs);
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = theme.name;
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new Event(THEME_EVENT));
  }
  return theme;
}
