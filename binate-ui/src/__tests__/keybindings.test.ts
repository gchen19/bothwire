import { describe, it, expect } from "vitest";
import {
  KEY_ACTIONS,
  DEFAULT_KEYBINDINGS,
  resolveKeybindings,
  normalizeShortcut,
  eventToShortcut,
  detectConflicts,
  reservedReason,
  terminalConflictReason,
  warningsFor,
} from "../keybindings";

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

describe("keybindings: resolveKeybindings", () => {
  it("merges stored values over defaults", () => {
    const merged = resolveKeybindings({ toggle_hex: "Cmd+Alt+H" });
    expect(merged.toggle_hex).toBe("Cmd+Alt+H");
    expect(merged.send_break).toBe(DEFAULT_KEYBINDINGS.send_break);
  });

  it("falls back to defaults when undefined", () => {
    expect(resolveKeybindings(undefined)).toEqual(DEFAULT_KEYBINDINGS);
    expect(resolveKeybindings(null)).toEqual(DEFAULT_KEYBINDINGS);
  });
});
