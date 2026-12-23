import { describe, it, expect, vi, afterEach } from "vitest";
import { renderHook } from "@testing-library/react";
import useKeyboardShortcuts from "../hooks/useKeyboardShortcuts";
import { resolveKeybindings, DEFAULT_KEYBINDINGS } from "../keybindings";
import { __setPlatformForTests } from "../platform";

afterEach(() => __setPlatformForTests(null));

/** Dispatch a keydown the way a real browser would, modifiers and all. */
function press(
  key: string,
  mods: { meta?: boolean; ctrl?: boolean; alt?: boolean; shift?: boolean } = {},
) {
  const e = new KeyboardEvent("keydown", {
    key,
    metaKey: !!mods.meta,
    ctrlKey: !!mods.ctrl,
    altKey: !!mods.alt,
    shiftKey: !!mods.shift,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(e);
  return e;
}

describe("useKeyboardShortcuts", () => {
  it("fires a Cmd binding on macOS", () => {
    __setPlatformForTests("macos");
    const toggleHex = vi.fn();
    renderHook(() =>
      useKeyboardShortcuts(resolveKeybindings(undefined), { toggle_hex: toggleHex }),
    );
    press("h", { meta: true, shift: true });
    expect(toggleHex).toHaveBeenCalledTimes(1);
  });

  // The bug: every non-macro default was Cmd+…, i.e. metaKey — Super/Windows,
  // which the window manager takes before the app ever sees it. So on Linux
  // and Windows the user pressed Ctrl and nothing happened (gh #233).
  it.each(["linux", "windows"] as const)("fires the same action from Ctrl on %s", (p) => {
    __setPlatformForTests(p);
    const toggleHex = vi.fn();
    renderHook(() =>
      useKeyboardShortcuts(resolveKeybindings(undefined), { toggle_hex: toggleHex }),
    );
    press("h", { ctrl: true, shift: true });
    expect(toggleHex).toHaveBeenCalledTimes(1);
  });

  it("still fires for a settings file written by an older, macOS-shaped build", () => {
    __setPlatformForTests("linux");
    const toggleHex = vi.fn();
    renderHook(() =>
      // Exactly what the Rust defaults have always written, on every platform.
      useKeyboardShortcuts(resolveKeybindings({ ...DEFAULT_KEYBINDINGS }), {
        toggle_hex: toggleHex,
      }),
    );
    press("h", { ctrl: true, shift: true });
    expect(toggleHex).toHaveBeenCalledTimes(1);
  });

  it("does not fire from the Super key off macOS", () => {
    __setPlatformForTests("linux");
    const toggleHex = vi.fn();
    renderHook(() =>
      useKeyboardShortcuts(resolveKeybindings(undefined), { toggle_hex: toggleHex }),
    );
    // Even if the window manager let a Super press through, Ctrl is the binding.
    press("h", { meta: true, shift: true });
    expect(toggleHex).not.toHaveBeenCalled();
  });

  it("leaves the terminal's control characters alone off macOS", () => {
    __setPlatformForTests("linux");
    const handlers = {
      send_break: vi.fn(),
      close_session: vi.fn(),
      prev_session: vi.fn(),
    };
    renderHook(() => useKeyboardShortcuts(resolveKeybindings(undefined), handlers));
    // Ctrl+B, Ctrl+W and Ctrl+[ (ESC) are bytes the device is owed. A blanket
    // Cmd -> Ctrl swap would have claimed all three.
    const ctrlB = press("b", { ctrl: true });
    const ctrlW = press("w", { ctrl: true });
    const ctrlBracket = press("[", { ctrl: true });
    expect(handlers.send_break).not.toHaveBeenCalled();
    expect(handlers.close_session).not.toHaveBeenCalled();
    expect(handlers.prev_session).not.toHaveBeenCalled();
    for (const e of [ctrlB, ctrlW, ctrlBracket]) {
      expect(e.defaultPrevented, `${e.key} was swallowed`).toBe(false);
    }
    // …and the Shift-ed forms this platform actually binds do fire.
    press("b", { ctrl: true, shift: true });
    expect(handlers.send_break).toHaveBeenCalledTimes(1);
  });

  it("ignores plain typing with no command-like modifier", () => {
    __setPlatformForTests("linux");
    const toggleHex = vi.fn();
    renderHook(() =>
      useKeyboardShortcuts(resolveKeybindings(undefined), { toggle_hex: toggleHex }),
    );
    press("h", { shift: true });
    expect(toggleHex).not.toHaveBeenCalled();
  });

  it("does nothing while disabled", () => {
    __setPlatformForTests("linux");
    const toggleHex = vi.fn();
    renderHook(() =>
      useKeyboardShortcuts(resolveKeybindings(undefined), { toggle_hex: toggleHex }, false),
    );
    press("h", { ctrl: true, shift: true });
    expect(toggleHex).not.toHaveBeenCalled();
  });
});
