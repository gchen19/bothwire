import { describe, it, expect, beforeEach, afterEach } from "vitest";
import {
  KEY_ACTIONS,
  DEFAULT_KEYBINDINGS,
  platformDefaultKeybindings,
  platformDefaultFor,
  resolveKeybindings,
  resolveShortcut,
  formatShortcut,
  modifierLabel,
  normalizeShortcut,
  eventToShortcut,
  detectConflicts,
  reservedReason,
  terminalConflictReason,
  warningsFor,
} from "../keybindings";
import { __setPlatformForTests } from "../platform";

// Every one of these behaviours is platform-dependent since gh #233, so no test
// may rely on whichever machine happens to be running the suite.
afterEach(() => __setPlatformForTests(null));

describe("keybindings: defaults", () => {
  it("has a default entry for every action", () => {
    for (const a of KEY_ACTIONS) {
      expect(DEFAULT_KEYBINDINGS).toHaveProperty(a.id);
    }
  });

  it("has no duplicate non-empty default bindings", () => {
    const conflicts = detectConflicts(DEFAULT_KEYBINDINGS);
    expect(conflicts).toEqual({});
  });
});

describe("keybindings: normalizeShortcut", () => {
  it("orders modifiers canonically and uppercases the key", () => {
    expect(normalizeShortcut("shift+cmd+h")).toBe("Cmd+Shift+H");
    expect(normalizeShortcut("ctrl + 1")).toBe("Ctrl+1");
    expect(normalizeShortcut("option+cmd+e")).toBe("Cmd+Alt+E");
  });

  it("normalizes modifier aliases", () => {
    expect(normalizeShortcut("command+shift+m")).toBe("Cmd+Shift+M");
    expect(normalizeShortcut("meta+w")).toBe("Cmd+W");
    expect(normalizeShortcut("control+shift+x")).toBe("Ctrl+Shift+X");
  });

  it("returns empty string for blank input", () => {
    expect(normalizeShortcut("")).toBe("");
    expect(normalizeShortcut("   ")).toBe("");
  });

  it("normalizes named keys", () => {
    expect(normalizeShortcut("cmd+ArrowRight")).toBe("Cmd+Right");
  });
});

describe("keybindings: eventToShortcut", () => {
  const mk = (over: Partial<Record<string, unknown>>) => ({
    key: "h",
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...over,
  });

  it("builds the canonical combo from an event", () => {
    expect(eventToShortcut(mk({ key: "h", metaKey: true, shiftKey: true }) as any)).toBe(
      "Cmd+Shift+H",
    );
    expect(eventToShortcut(mk({ key: "1", ctrlKey: true }) as any)).toBe("Ctrl+1");
  });

  it("returns null for a bare modifier press", () => {
    expect(eventToShortcut(mk({ key: "Meta", metaKey: true }) as any)).toBeNull();
    expect(eventToShortcut(mk({ key: "Shift", shiftKey: true }) as any)).toBeNull();
  });
});

describe("keybindings: detectConflicts", () => {
  it("reports shortcuts bound to more than one action", () => {
    const conflicts = detectConflicts({
      a: "Cmd+Shift+H",
      b: "Cmd+Shift+H",
      c: "Cmd+B",
    });
    expect(conflicts).toHaveProperty("Cmd+Shift+H");
    expect(conflicts["Cmd+Shift+H"].sort()).toEqual(["a", "b"]);
    expect(conflicts).not.toHaveProperty("Cmd+B");
  });

  it("ignores unbound (empty) actions", () => {
    expect(detectConflicts({ a: "", b: "" })).toEqual({});
  });

  it("treats differently-formatted equivalents as conflicts", () => {
    const conflicts = detectConflicts({ a: "Cmd+Shift+H", b: "shift+cmd+h" });
    expect(conflicts).toHaveProperty("Cmd+Shift+H");
  });
});

describe("keybindings: reserved + terminal warnings", () => {
  beforeEach(() => __setPlatformForTests("macos"));

  it("flags OS-reserved combinations", () => {
    expect(reservedReason("Cmd+Space")).toMatch(/Spotlight/);
    expect(reservedReason("Cmd+Q")).toMatch(/quit/i);
    expect(reservedReason("Cmd+1")).toMatch(/Mission Control|Spaces/);
  });

  it("does not flag safe combinations", () => {
    expect(reservedReason("Cmd+Shift+H")).toBeNull();
    expect(reservedReason("")).toBeNull();
  });

  it("flags Ctrl+letter as a terminal conflict but not Ctrl+digit", () => {
    expect(terminalConflictReason("Ctrl+C")).toMatch(/terminal/);
    expect(terminalConflictReason("Ctrl+1")).toBeNull();
  });

  it("aggregates warnings", () => {
    expect(warningsFor("Cmd+Shift+H")).toEqual([]);
    expect(warningsFor("Ctrl+L").length).toBeGreaterThan(0);
  });
});

describe("keybindings: resolveKeybindings (macOS)", () => {
  beforeEach(() => __setPlatformForTests("macos"));

  it("merges stored values over defaults", () => {
    const merged = resolveKeybindings({ toggle_hex: "Cmd+Alt+H" });
    expect(merged.toggle_hex).toBe("Cmd+Alt+H");
    expect(merged.send_break).toBe(DEFAULT_KEYBINDINGS.send_break);
  });

  it("falls back to defaults when undefined", () => {
    expect(resolveKeybindings(undefined)).toEqual(DEFAULT_KEYBINDINGS);
    expect(resolveKeybindings(null)).toEqual(DEFAULT_KEYBINDINGS);
  });

  // gh #341: `reconnect` had no handler and was removed. Every settings.json
  // written before that still holds it, and a stored binding for an action
  // that doesn't exist would claim its combo in the conflict check forever.
  it("drops stored bindings for actions that no longer exist", () => {
    expect(KEY_ACTIONS.map((a) => a.id)).not.toContain("reconnect");
    const merged = resolveKeybindings({ ...DEFAULT_KEYBINDINGS, reconnect: "Cmd+Shift+R" });
    expect(merged).not.toHaveProperty("reconnect");
    expect(detectConflicts({ ...merged, toggle_hex: "Cmd+Shift+R" })).toEqual({});
  });
});


// ── Platform-aware resolution (gh #233) ──────────────────────────────────────
//
// Fourteen of the twenty-three defaults were `Cmd+…`, and `Cmd` is `metaKey` —
// Super/Windows, which the window manager takes before the app sees it. So on
// Linux and Windows those bindings could never fire.

describe("keybindings: platform defaults", () => {
  it("leaves the macOS defaults exactly as stored", () => {
    __setPlatformForTests("macos");
    expect(platformDefaultKeybindings()).toEqual(DEFAULT_KEYBINDINGS);
  });

  it.each(["linux", "windows"] as const)("uses Ctrl, never Cmd, on %s", (p) => {
    __setPlatformForTests(p);
    const defaults = platformDefaultKeybindings();
    for (const [id, shortcut] of Object.entries(defaults)) {
      expect(shortcut, `${id} = ${shortcut}`).not.toMatch(/Cmd/);
    }
    expect(defaults.toggle_hex).toBe("Ctrl+Shift+H");
    expect(defaults.open_settings).toBe("Ctrl+,");
    // Macro bindings were already Ctrl and must not have moved.
    expect(defaults.run_macro_1).toBe("Ctrl+1");
    // Unbound stays unbound rather than becoming a stray "Ctrl".
    expect(defaults.send_file).toBe("");
  });

  it("never hands the app a terminal control character off macOS", () => {
    __setPlatformForTests("linux");
    for (const [id, shortcut] of Object.entries(platformDefaultKeybindings())) {
      expect(
        terminalConflictReason(shortcut),
        `${id} = ${shortcut} would eat a control byte the device is owed`,
      ).toBeNull();
      // Ctrl+[ is ESC and Ctrl+] is GS — control bytes that the regex in
      // terminalConflictReason (letters only) does not catch.
      expect(shortcut, `${id}`).not.toMatch(/^Ctrl\+[[\]\\^_]$/);
    }
  });

  it("gives the bare Cmd+letter defaults a Shift off macOS", () => {
    __setPlatformForTests("windows");
    const defaults = platformDefaultKeybindings();
    expect(defaults.send_break).toBe("Ctrl+Shift+B");   // not Ctrl+B
    expect(defaults.close_session).toBe("Ctrl+Shift+W"); // not Ctrl+W
    expect(defaults.next_session).toBe("Ctrl+Shift+]");  // Ctrl+] is GS
    expect(defaults.prev_session).toBe("Ctrl+Shift+[");  // Ctrl+[ is ESC
  });

  it("has no duplicate defaults on any platform", () => {
    for (const p of ["macos", "linux", "windows"] as const) {
      __setPlatformForTests(p);
      expect(detectConflicts(platformDefaultKeybindings()), p).toEqual({});
    }
  });

  it("resolves one action at a time the same way as the whole table", () => {
    __setPlatformForTests("linux");
    const table = platformDefaultKeybindings();
    for (const a of KEY_ACTIONS) {
      expect(platformDefaultFor(a)).toBe(table[a.id]);
    }
  });
});

describe("keybindings: resolveShortcut", () => {
  it("passes Cmd through untouched on macOS", () => {
    __setPlatformForTests("macos");
    expect(resolveShortcut("Cmd+Shift+H")).toBe("Cmd+Shift+H");
    expect(resolveShortcut("Mod+Shift+H")).toBe("Cmd+Shift+H");
  });

  it("turns both Cmd and Mod into Ctrl off macOS", () => {
    __setPlatformForTests("linux");
    expect(resolveShortcut("Cmd+Shift+H")).toBe("Ctrl+Shift+H");
    expect(resolveShortcut("Mod+Shift+H")).toBe("Ctrl+Shift+H");
  });

  it("keeps the canonical modifier order after the swap", () => {
    __setPlatformForTests("linux");
    expect(resolveShortcut("Shift+Alt+Cmd+H")).toBe("Ctrl+Alt+Shift+H");
  });

  it("does not produce a doubled modifier when both are present", () => {
    __setPlatformForTests("linux");
    expect(resolveShortcut("Cmd+Ctrl+F")).toBe("Ctrl+F");
  });

  it("is idempotent and safe on empty input", () => {
    __setPlatformForTests("linux");
    expect(resolveShortcut(resolveShortcut("Cmd+Shift+H"))).toBe("Ctrl+Shift+H");
    expect(resolveShortcut("")).toBe("");
    expect(resolveShortcut("   ")).toBe("");
  });
});

describe("keybindings: upgrading a settings file written by an older build", () => {
  // The Rust side has always written the macOS table into settings.json on
  // every platform, so this is what every existing Linux/Windows install has.
  const storedMacDefaults = { ...DEFAULT_KEYBINDINGS };

  it("turns carried-over macOS defaults into working platform defaults", () => {
    __setPlatformForTests("linux");
    expect(resolveKeybindings(storedMacDefaults)).toEqual(platformDefaultKeybindings());
  });

  it("keeps a binding the user actually chose, resolved to a usable modifier", () => {
    __setPlatformForTests("linux");
    const merged = resolveKeybindings({ ...storedMacDefaults, toggle_hex: "Cmd+Alt+H" });
    expect(merged.toggle_hex).toBe("Ctrl+Alt+H");
    // …and everything they did not touch still moves to the platform default.
    expect(merged.send_break).toBe("Ctrl+Shift+B");
  });

  it("does not disturb a chosen binding that was already Ctrl", () => {
    __setPlatformForTests("linux");
    expect(resolveKeybindings({ toggle_hex: "Ctrl+Alt+J" }).toggle_hex).toBe("Ctrl+Alt+J");
  });

  it("changes nothing on macOS", () => {
    __setPlatformForTests("macos");
    expect(resolveKeybindings(storedMacDefaults)).toEqual(DEFAULT_KEYBINDINGS);
  });

  it("still fills in an action the stored map predates", () => {
    __setPlatformForTests("linux");
    expect(resolveKeybindings({ toggle_hex: "Ctrl+Alt+J" }).open_settings).toBe("Ctrl+,");
  });
});

describe("keybindings: platform-aware warnings", () => {
  it("stops offering macOS reasons off macOS", () => {
    __setPlatformForTests("windows");
    // A Windows user rebinding a key used to be told Cmd+H "hides the app".
    expect(reservedReason("Cmd+H")).not.toMatch(/hide the app/);
    expect(reservedReason("Cmd+1")).not.toMatch(/Mission Control/);
  });

  it("names the window manager's own reservations off macOS", () => {
    __setPlatformForTests("windows");
    expect(reservedReason("Alt+F4")).toMatch(/close the window/);
    expect(reservedReason("Ctrl+Shift+Escape")).toMatch(/Task Manager/);
    expect(reservedReason("Cmd+L")).toMatch(/lock the screen/i);
    // Any Super chord, not just the enumerated ones.
    expect(reservedReason("Cmd+Shift+H")).toMatch(/Super|Windows key/);
  });

  it("does not flag the platform's own defaults as reserved", () => {
    for (const p of ["macos", "linux", "windows"] as const) {
      __setPlatformForTests(p);
      for (const [id, shortcut] of Object.entries(platformDefaultKeybindings())) {
        expect(warningsFor(shortcut), `${p}: ${id} = ${shortcut}`).toEqual([]);
      }
    }
  });
});

describe("keybindings: display formatting", () => {
  it("labels the command modifier per platform", () => {
    __setPlatformForTests("macos");
    expect(modifierLabel()).toBe("Cmd");
    __setPlatformForTests("linux");
    expect(modifierLabel()).toBe("Ctrl");
  });

  it("formats a shortcut the way this platform's user would press it", () => {
    __setPlatformForTests("macos");
    expect(formatShortcut("Mod+F")).toBe("Cmd+F");
    __setPlatformForTests("windows");
    expect(formatShortcut("Mod+F")).toBe("Ctrl+F");
    // A literal Cmd is resolved too: the hex pane's search hint (removed in
    // gh #341) rendered "Cmd+F to search" on Linux before it went through this.
    expect(formatShortcut("Cmd+F")).toBe("Ctrl+F");
  });
});
