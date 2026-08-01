// Keyboard-shortcut customization: action catalog, shortcut parsing/formatting,
// and conflict detection. Pure module (no React/Tauri) so it is easily testable.
//
// Canonical shortcut string format: modifiers in fixed order
// (Cmd, Ctrl, Alt, Shift) joined by "+" followed by the key, e.g.
// "Cmd+Shift+H", "Ctrl+1", "Cmd+]". The default table mirrors the Rust
// `DEFAULT_KEYBINDINGS` in `src-tauri/src/settings.rs` and the design in
// `docs/keyboard-shortcut-customization.md`.

export interface KeyActionDef {
  id: string;
  label: string;
  category: string;
  /** Default canonical shortcut. Empty string = ships unbound but remappable. */
  default: string;
}

export const KEY_ACTIONS: KeyActionDef[] = [
  // Connection management
  { id: "new_connection", label: "New Connection", category: "Connection", default: "Cmd+Shift+N" },
  { id: "close_session", label: "Close Session", category: "Connection", default: "Cmd+W" },
  { id: "reconnect", label: "Reconnect / Disconnect", category: "Connection", default: "Cmd+Shift+R" },
  { id: "next_session", label: "Next Session", category: "Connection", default: "Cmd+]" },
  { id: "prev_session", label: "Previous Session", category: "Connection", default: "Cmd+[" },
  // Terminal & data
  { id: "send_break", label: "Send Break", category: "Terminal & Data", default: "Cmd+B" },
  { id: "clear_terminal", label: "Clear Terminal", category: "Terminal & Data", default: "Cmd+Shift+X" },
  { id: "send_file", label: "Send File", category: "Terminal & Data", default: "" },
  { id: "cycle_line_ending", label: "Cycle Line Ending", category: "Terminal & Data", default: "Cmd+Shift+E" },
  { id: "toggle_dtr", label: "Toggle DTR", category: "Terminal & Data", default: "Cmd+Shift+T" },
  { id: "toggle_rts", label: "Toggle RTS", category: "Terminal & Data", default: "Cmd+Shift+Y" },
  // View panels
  { id: "toggle_hex", label: "Toggle Hex View", category: "View", default: "Cmd+Shift+H" },
  { id: "toggle_decoder", label: "Toggle Decoder View", category: "View", default: "Cmd+Shift+D" },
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

/** The built-in defaults as an id -> shortcut map. */
export const DEFAULT_KEYBINDINGS: Record<string, string> = Object.fromEntries(
  KEY_ACTIONS.map((a) => [a.id, a.default]),
);

/**
 * Merge stored bindings over the built-in defaults so newly added actions
 * always have a value even if the persisted map predates them.
 */
export function resolveKeybindings(
  stored: Record<string, string> | undefined | null,
): Record<string, string> {
  return { ...DEFAULT_KEYBINDINGS, ...(stored ?? {}) };
}

const MODIFIER_ORDER = ["Cmd", "Ctrl", "Alt", "Shift"] as const;

/** Map of accepted modifier aliases to their canonical token. */
const MODIFIER_ALIASES: Record<string, string> = {
  cmd: "Cmd",
  command: "Cmd",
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

/** macOS / window-manager reserved combinations the app should never claim. */
const RESERVED_SHORTCUTS: Record<string, string> = {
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
 * Returns a human-readable reason if the shortcut is known to be reserved by
 * the OS (so it would never reach the app), otherwise null.
 */
export function reservedReason(shortcut: string): string | null {
  const norm = normalizeShortcut(shortcut);
  if (!norm) return null;
  if (RESERVED_SHORTCUTS[norm]) return RESERVED_SHORTCUTS[norm];
  // Cmd+digit collides with Mission Control / Spaces switching.
  if (/^Cmd\+[0-9]$/.test(norm)) {
    return "Cmd+digit may be intercepted by Mission Control / Spaces";
  }
  return null;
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
