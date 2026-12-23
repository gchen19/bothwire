// Keyboard-shortcut customization: action catalog, shortcut parsing/formatting,
// and conflict detection. Pure module (no React/Tauri) so it is easily testable.
//
// Canonical shortcut string format: modifiers in fixed order
// (Cmd, Ctrl, Alt, Shift) joined by "+" followed by the key, e.g.
// "Cmd+Shift+H", "Ctrl+1", "Cmd+]". The `default` column mirrors the Rust
// `DEFAULT_KEYBINDINGS` in `src-tauri/src/settings.rs` — that is what gets
// written to settings.json — and the design in
// `docs/design/keyboard-shortcut-customization.md`.
//
// Defaults are macOS-shaped in storage but **not** what a Linux or Windows user
// gets (gh #233): `Cmd` is `metaKey`, i.e. Super/Windows, which the window
// manager grabs. `platformDefaultKeybindings()` translates. See `defaultOther`
// below for why that is not a blanket Cmd->Ctrl substitution.

import { isMacOS, primaryModifier } from "./platform";

export interface KeyActionDef {
  id: string;
  label: string;
  category: string;
  /**
   * Default canonical shortcut, in macOS form — the value the Rust settings
   * default writes. Empty string = ships unbound but remappable.
   */
  default: string;
  /**
   * Default on Linux and Windows, when swapping `Cmd` for `Ctrl` would land on
   * a **terminal control character**. `Ctrl+B`, `Ctrl+W` and `Ctrl+[` (ESC) are
   * bytes the device is entitled to receive; the app must not eat them, which
   * is the same rule `terminalConflictReason` already enforces for user
   * bindings. Where this is absent, `Cmd` -> `Ctrl` is safe: `Ctrl+Shift+<x>`
   * and `Ctrl+<digit>` are not control characters.
   */
  defaultOther?: string;
}

export const KEY_ACTIONS: KeyActionDef[] = [
  // Connection management
  { id: "new_connection", label: "New Connection", category: "Connection", default: "Cmd+Shift+N" },
  { id: "close_session", label: "Close Session", category: "Connection", default: "Cmd+W", defaultOther: "Ctrl+Shift+W" },
  { id: "next_session", label: "Next Session", category: "Connection", default: "Cmd+]", defaultOther: "Ctrl+Shift+]" },
  { id: "prev_session", label: "Previous Session", category: "Connection", default: "Cmd+[", defaultOther: "Ctrl+Shift+[" },
  // Terminal & data
  { id: "send_break", label: "Send Break", category: "Terminal & Data", default: "Cmd+B", defaultOther: "Ctrl+Shift+B" },
  { id: "clear_terminal", label: "Clear Terminal", category: "Terminal & Data", default: "Cmd+Shift+X" },
  { id: "send_file", label: "Send File", category: "Terminal & Data", default: "" },
  { id: "cycle_line_ending", label: "Cycle Line Ending", category: "Terminal & Data", default: "Cmd+Shift+E" },
  { id: "toggle_dtr", label: "Toggle DTR", category: "Terminal & Data", default: "Cmd+Shift+T" },
  { id: "toggle_rts", label: "Toggle RTS", category: "Terminal & Data", default: "Cmd+Shift+Y" },
  // View panels
  { id: "toggle_hex", label: "Toggle Hex View", category: "View", default: "Cmd+Shift+H" },
  { id: "toggle_decoder", label: "Toggle Decoder View", category: "View", default: "Cmd+Shift+D" },
  { id: "toggle_activity", label: "Toggle Activity Panel", category: "View", default: "Cmd+Shift+A" },
  { id: "toggle_script", label: "Toggle Script Panel", category: "View", default: "Cmd+Shift+P" },
  // Cycles the sessions pane expanded → rail → hidden (gh #192).
  { id: "toggle_sidebar", label: "Cycle Sessions Pane", category: "View", default: "Cmd+Shift+S" },
  { id: "open_settings", label: "Open Settings", category: "View", default: "Cmd+," },
  // Logging
  { id: "toggle_logging", label: "Start / Stop Logging", category: "Logging", default: "Cmd+Shift+L" },
  // Macros
  { id: "open_macro_list", label: "Open Macro List", category: "Macros", default: "Cmd+Shift+M" },
  { id: "run_macro_1", label: "Run Macro 1", category: "Macros", default: "Ctrl+1" },
  { id: "run_macro_2", label: "Run Macro 2", category: "Macros", default: "Ctrl+2" },
  { id: "run_macro_3", label: "Run Macro 3", category: "Macros", default: "Ctrl+3" },
  { id: "run_macro_4", label: "Run Macro 4", category: "Macros", default: "Ctrl+4" },
  { id: "run_macro_5", label: "Run Macro 5", category: "Macros", default: "Ctrl+5" },
  { id: "run_macro_6", label: "Run Macro 6", category: "Macros", default: "Ctrl+6" },
  { id: "run_macro_7", label: "Run Macro 7", category: "Macros", default: "Ctrl+7" },
  { id: "run_macro_8", label: "Run Macro 8", category: "Macros", default: "Ctrl+8" },
  { id: "run_macro_9", label: "Run Macro 9", category: "Macros", default: "Ctrl+9" },
];

/** Ordered list of categories as they should appear in the UI. */
export const KEY_CATEGORIES: string[] = KEY_ACTIONS.reduce<string[]>((acc, a) => {
  if (!acc.includes(a.category)) acc.push(a.category);
  return acc;
}, []);

/**
 * The built-in defaults in **storage form** (macOS-shaped), matching the Rust
 * `DEFAULT_KEYBINDINGS`. This is what a settings file contains; it is not
 * necessarily what the running app uses — see [[platformDefaultKeybindings]].
 */
export const DEFAULT_KEYBINDINGS: Record<string, string> = Object.fromEntries(
  KEY_ACTIONS.map((a) => [a.id, a.default]),
);

/**
 * The defaults this platform should actually use (gh #233).
 *
 * On macOS these are `DEFAULT_KEYBINDINGS` unchanged. Elsewhere each `Cmd`
 * becomes `Ctrl`, except where an action declares a `defaultOther` because the
 * naive swap would land on a terminal control character.
 */
export function platformDefaultKeybindings(): Record<string, string> {
  return Object.fromEntries(
    KEY_ACTIONS.map((a) => [a.id, platformDefaultFor(a)]),
  );
}

/** The default for one action on this platform. */
export function platformDefaultFor(action: KeyActionDef): string {
  if (isMacOS() || !action.default) return action.default;
  return action.defaultOther ?? resolveShortcut(action.default);
}

/**
 * Rewrite a shortcut into the form this platform can actually receive.
 *
 * `Mod` is the platform-neutral spelling of "the command modifier". A literal
 * `Cmd` off macOS is treated the same way, because `Cmd` is `metaKey` — the
 * Super/Windows key, which the window manager takes before the app sees it. A
 * binding that can never fire is not a binding worth preserving verbatim, and
 * every `Cmd+…` in a settings file got there from the macOS-shaped defaults
 * rather than from a Linux user pressing Super (which `eventToShortcut` cannot
 * even produce there).
 */
export function resolveShortcut(shortcut: string): string {
  const norm = normalizeShortcut(shortcut);
  if (!norm) return "";
  if (isMacOS()) return norm;
  const parts = norm.split("+");
  const key = parts.pop() ?? "";
  const mods = new Set(parts.map((m) => (m === "Cmd" ? "Ctrl" : m)));
  return [...MODIFIER_ORDER.filter((m) => mods.has(m)), key]
    .filter(Boolean)
    .join("+");
}

/**
 * Merge stored bindings over this platform's defaults, so newly added actions
 * always have a value even if the persisted map predates them.
 *
 * A stored value that is *identical to the macOS default* is treated as an
 * untouched default rather than as a choice, and yields this platform's default
 * instead (gh #233). That is the whole upgrade path: the Rust side has always
 * written the macOS table into settings.json on every platform, so without this
 * every existing Linux and Windows install would keep the fourteen bindings
 * that cannot fire. A binding the user actually changed is theirs, and is only
 * passed through `resolveShortcut`.
 */
export function resolveKeybindings(
  stored: Record<string, string> | undefined | null,
): Record<string, string> {
  const out = platformDefaultKeybindings();
  for (const [id, shortcut] of Object.entries(stored ?? {})) {
    // An action that no longer exists (`reconnect`, removed in gh #341 because
    // nothing handled it) is dropped, or its stored combo would still claim a
    // key in the conflict check.
    if (!(id in DEFAULT_KEYBINDINGS)) continue;
    if (shortcut === DEFAULT_KEYBINDINGS[id]) continue; // untouched default
    out[id] = resolveShortcut(shortcut);
  }
  return out;
}

const MODIFIER_ORDER = ["Cmd", "Ctrl", "Alt", "Shift"] as const;

/** Map of accepted modifier aliases to their canonical token. */
const MODIFIER_ALIASES: Record<string, string> = {
  cmd: "Cmd",
  command: "Cmd",
  // The platform-neutral spelling. Normalizes to the storage form (`Cmd`);
  // `resolveShortcut` turns it into what this platform can receive (gh #233).
  mod: "Cmd",
  meta: "Cmd",
  super: "Cmd",
  win: "Cmd",
  ctrl: "Ctrl",
  control: "Ctrl",
  alt: "Alt",
  option: "Alt",
  opt: "Alt",
  shift: "Shift",
};

/** Normalize a single key token to its canonical display form. */
function normalizeKey(key: string): string {
  if (key.length === 1) {
    return key.toUpperCase();
  }
  const lower = key.toLowerCase();
  const named: Record<string, string> = {
    arrowup: "Up",
    arrowdown: "Down",
    arrowleft: "Left",
    arrowright: "Right",
    " ": "Space",
    space: "Space",
    escape: "Escape",
    esc: "Escape",
    enter: "Enter",
    return: "Enter",
    tab: "Tab",
    backspace: "Backspace",
    delete: "Delete",
  };
  if (named[lower]) return named[lower];
  // Function keys and the like: keep as-is with first letter upper.
  return key.length > 1 ? key[0].toUpperCase() + key.slice(1) : key.toUpperCase();
}

/**
 * Parse a free-form shortcut string ("cmd+shift+h", "Ctrl + 1") into the
 * canonical form. Returns "" for an empty/whitespace input.
 */
export function normalizeShortcut(shortcut: string): string {
  const trimmed = shortcut.trim();
  if (!trimmed) return "";
  const parts = trimmed.split("+").map((p) => p.trim()).filter(Boolean);
  const mods = new Set<string>();
  let key = "";
  for (const part of parts) {
    const alias = MODIFIER_ALIASES[part.toLowerCase()];
    if (alias) {
      mods.add(alias);
    } else {
      key = normalizeKey(part);
    }
  }
  const ordered = MODIFIER_ORDER.filter((m) => mods.has(m));
  return [...ordered, key].filter(Boolean).join("+");
}

/**
 * Convert a keyboard event into a canonical shortcut string, or null when the
 * event is a bare modifier press (so the recorder keeps waiting for a real key).
 */
export function eventToShortcut(e: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}): string | null {
  const key = e.key;
  if (key === "Meta" || key === "Control" || key === "Alt" || key === "Shift") {
    return null;
  }
  const mods: string[] = [];
  if (e.metaKey) mods.push("Cmd");
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  return [...mods, normalizeKey(key)].join("+");
}

/**
 * Detect duplicate bindings. Returns a map of shortcut -> action ids for every
 * shortcut bound to more than one action. Empty (unbound) values are ignored.
 */
export function detectConflicts(
  bindings: Record<string, string>,
): Record<string, string[]> {
  const byShortcut: Record<string, string[]> = {};
  for (const [actionId, shortcut] of Object.entries(bindings)) {
    const norm = normalizeShortcut(shortcut);
    if (!norm) continue;
    (byShortcut[norm] ||= []).push(actionId);
  }
  const conflicts: Record<string, string[]> = {};
  for (const [shortcut, ids] of Object.entries(byShortcut)) {
    if (ids.length > 1) conflicts[shortcut] = ids;
  }
  return conflicts;
}

/** macOS combinations the system takes before the app sees them. */
const RESERVED_MACOS: Record<string, string> = {
  "Cmd+Space": "Reserved by Spotlight",
  "Cmd+Tab": "Reserved by the app switcher",
  "Cmd+Q": "Reserved to quit the app",
  "Cmd+H": "Reserved to hide the app",
  "Cmd+M": "Reserved to minimize the window",
  "Cmd+Shift+3": "Reserved for screenshots",
  "Cmd+Shift+4": "Reserved for screenshots",
  "Cmd+Shift+5": "Reserved for screenshots",
  "Cmd+Ctrl+Space": "Reserved for the Character Viewer",
  "Cmd+Ctrl+F": "Reserved to toggle full screen",
};

/**
 * Windows / Linux equivalents (gh #233). Before this, a Windows user rebinding
 * a key was told that `Cmd+H` is "Reserved to hide the app" — advice for an
 * operating system they are not running, about a modifier they cannot press.
 *
 * `Cmd` here is `metaKey`, i.e. Super / the Windows key. Those entries stay
 * reachable because `eventToShortcut` still reports a Super press, even though
 * nothing can bind to it.
 */
const RESERVED_OTHER: Record<string, string> = {
  "Alt+Tab": "Reserved by the window switcher",
  "Alt+F4": "Reserved to close the window",
  "Cmd+L": "Reserved to lock the screen",
  "Cmd+D": "Reserved to show the desktop",
  "Cmd+Tab": "Reserved by the window switcher",
  "Ctrl+Alt+Delete": "Reserved by the operating system",
  "Ctrl+Shift+Escape": "Reserved by Task Manager",
};

/**
 * Returns a human-readable reason if the shortcut is known to be reserved by
 * the OS (so it would never reach the app), otherwise null. Platform-aware:
 * the answer depends on which window manager is going to eat the keystroke.
 */
export function reservedReason(shortcut: string): string | null {
  const norm = normalizeShortcut(shortcut);
  if (!norm) return null;
  if (isMacOS()) {
    if (RESERVED_MACOS[norm]) return RESERVED_MACOS[norm];
    // Cmd+digit collides with Mission Control / Spaces switching.
    if (/^Cmd\+[0-9]$/.test(norm)) {
      return "Cmd+digit may be intercepted by Mission Control / Spaces";
    }
    return null;
  }
  if (RESERVED_OTHER[norm]) return RESERVED_OTHER[norm];
  // A bare Super chord never reaches the app: the window manager claims the key
  // itself, which is the whole reason the Cmd-shaped defaults were dead here.
  if (/^Cmd(\+|$)/.test(norm)) {
    return "The Super / Windows key is claimed by the window manager";
  }
  return null;
}

/**
 * How a shortcut should be written for this platform's user.
 *
 * One formatter so a label and a hint string can never disagree — the hex
 * pane's search hint used to read "Cmd+F" on Linux because it was baked into
 * the translations (gh #233).
 */
export function formatShortcut(shortcut: string): string {
  return resolveShortcut(shortcut);
}

/**
 * The command modifier as it should be shown to this platform's user: `Cmd` or
 * `Ctrl`. For interpolating into translated strings.
 */
export function modifierLabel(): string {
  return primaryModifier();
}

/**
 * Returns a reason if the shortcut collides with terminal control input
 * (a plain Ctrl+letter), otherwise null. Ctrl+digit is safe.
 */
export function terminalConflictReason(shortcut: string): string | null {
  const norm = normalizeShortcut(shortcut);
  if (/^Ctrl\+[A-Z]$/.test(norm)) {
    return "Ctrl+letter collides with terminal control characters";
  }
  return null;
}

/** Convenience: every warning for a single shortcut, in priority order. */
export function warningsFor(shortcut: string): string[] {
  const out: string[] = [];
  const reserved = reservedReason(shortcut);
  if (reserved) out.push(reserved);
  const term = terminalConflictReason(shortcut);
  if (term) out.push(term);
  return out;
}
