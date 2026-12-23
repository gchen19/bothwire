import { useEffect, useRef } from "react";
import { eventToShortcut, resolveShortcut } from "../keybindings";

export type ShortcutHandlers = Record<string, () => void>;

/**
 * Registers a single global keydown listener that maps the pressed key
 * combination to an action id via the resolved keybindings, then invokes the
 * matching handler.
 *
 * Only combinations that include a Cmd/Ctrl/Alt modifier are acted on, so plain
 * typing into the terminal or form fields is never hijacked. Handlers and
 * bindings are read through refs so the listener is registered once.
 */
export default function useKeyboardShortcuts(
  bindings: Record<string, string>,
  handlers: ShortcutHandlers,
  enabled: boolean = true,
) {
  const bindingsRef = useRef(bindings);
  const handlersRef = useRef(handlers);
  const enabledRef = useRef(enabled);

  bindingsRef.current = bindings;
  handlersRef.current = handlers;
  enabledRef.current = enabled;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!enabledRef.current) return;
      // Require a "command-like" modifier so we never steal ordinary typing.
      if (!e.metaKey && !e.ctrlKey && !e.altKey) return;

      const pressed = eventToShortcut(e);
      if (!pressed) return;

      // Find the action whose binding matches the pressed combo. The *binding*
      // is resolved to this platform's modifier so a `Cmd+…` value that reached
      // this hook without passing `resolveKeybindings` still matches a Ctrl
      // press on Linux/Windows (gh #233).
      //
      // The pressed combo is deliberately NOT resolved. Doing both sides would
      // also make a Super press match a Ctrl binding — harmless in practice,
      // since the window manager eats Super long before this listener runs, but
      // it would mean the hook could not tell the two keys apart at all.
      let matchedAction: string | null = null;
      for (const [actionId, shortcut] of Object.entries(bindingsRef.current)) {
        if (shortcut && resolveShortcut(shortcut) === pressed) {
          matchedAction = actionId;
          break;
        }
      }
      if (!matchedAction) return;

      const handler = handlersRef.current[matchedAction];
      if (!handler) return;

      e.preventDefault();
      e.stopPropagation();
      handler();
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}
