import { useEffect, useLayoutEffect, useRef } from "react";

interface MenuItem {
  label: string;
  onClick: () => void;
}

interface ContextMenuProps {
  items: MenuItem[];
  position: { x: number; y: number };
  onClose: () => void;
  /** Accessible name for the menu, e.g. the session it acts on. */
  label?: string;
}

/**
 * A right-click menu — and, since gh #322, a keyboard one.
 *
 * It was a `<div>` of buttons only a pointer could reach: nothing moved focus
 * into it, arrow keys did nothing, and Escape closed it with focus dropped on
 * `<body>`. It now follows the WAI-ARIA menu pattern: `role="menu"` of
 * `menuitem`s, focus on the first item when it opens, Up/Down (wrapping) and
 * Home/End between items, Enter/Space to activate (they are real buttons), and
 * Escape or Tab to close with focus handed back to whatever opened it.
 */
export default function ContextMenu({ items, position, onClose, label }: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  useLayoutEffect(() => {
    onCloseRef.current = onClose;
  });

  useEffect(() => {
    const handleClick = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    const handleEsc = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("mousedown", handleClick);
    document.addEventListener("keydown", handleEsc);
    return () => {
      document.removeEventListener("mousedown", handleClick);
      document.removeEventListener("keydown", handleEsc);
    };
  }, [onClose]);

  // Focus in on open, back to the opener on close. The opener is whatever held
  // focus when the menu mounted — the session row for Shift+F10, or wherever
  // focus was for a right-click — and is skipped if it has gone (closing a
  // session removes its row) or focus was deliberately put somewhere else.
  useLayoutEffect(() => {
    const menu = menuRef.current;
    const previous = document.activeElement;
    const opener =
      previous instanceof HTMLElement && previous !== document.body ? previous : null;
    menu?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    return () => {
      const now = document.activeElement;
      const focusLost = !now || now === document.body || (menu?.contains(now) ?? false);
      if (opener && opener.isConnected && focusLost) opener.focus();
    };
  }, []);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    const menu = menuRef.current;
    if (!menu) return;
    const entries = Array.from(menu.querySelectorAll<HTMLElement>('[role="menuitem"]'));
    if (entries.length === 0) return;
    const at = entries.indexOf(document.activeElement as HTMLElement);
    let next: number | null = null;
    if (e.key === "ArrowDown") next = at < 0 ? 0 : (at + 1) % entries.length;
    else if (e.key === "ArrowUp")
      next = at < 0 ? entries.length - 1 : (at - 1 + entries.length) % entries.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = entries.length - 1;
    else if (e.key === "Tab") {
      // A menu is one stop, not a sequence of them: Tab dismisses it.
      e.preventDefault();
      onCloseRef.current();
      return;
    }
    if (next === null) return;
    e.preventDefault();
    entries[next].focus();
  };

  return (
    // The menu's keyboard handling lives on the container so every item shares
    // one roving-focus implementation.
    <div
      ref={menuRef}
      className="context-menu"
      data-testid="context-menu"
      role="menu"
      aria-label={label}
      onKeyDown={handleKeyDown}
      style={{ left: position.x, top: position.y }}
    >
      {items.map((item, i) => (
        <button
          key={i}
          className="context-menu-item"
          role="menuitem"
          tabIndex={-1}
          onClick={() => {
            item.onClick();
            onClose();
          }}
          data-testid={`context-menu-item-${i}`}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}
