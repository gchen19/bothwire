import { useCallback, useLayoutEffect, useRef } from "react";

/**
 * What counts as a Tab stop inside a dialog.
 *
 * Deliberately close to what a browser does rather than a bare `button, input…`
 * list: a control inside a closed `<details>` is not reachable (only its
 * `<summary>` is), and neither is anything `hidden`, `inert` or `display: none`.
 * Getting this wrong breaks the trap in the direction that matters — if the list
 * ends on a control the browser would skip, the real last control is not
 * recognised as last and Tab walks straight out of the dialog.
 */
const TABBABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "summary",
  "[tabindex]",
  "[contenteditable='true']",
].join(",");

function isReachable(el: HTMLElement, root: HTMLElement): boolean {
  if (el.tabIndex < 0 && el.tagName !== "SUMMARY") return false;
  for (let node: HTMLElement | null = el; node && node !== root; node = node.parentElement) {
    if (node.hidden || node.hasAttribute("inert")) return false;
    const style = window.getComputedStyle(node);
    if (style.display === "none" || style.visibility === "hidden") return false;
    // Inside a closed <details>, only that details' own <summary> is reachable.
    const parent: HTMLElement | null = node.parentElement;
    if (parent instanceof HTMLDetailsElement && !parent.open) {
      const ownSummary: Element | null = parent.querySelector(":scope > summary");
      if (node !== ownSummary) return false;
    }
  }
  return true;
}

/**
 * The Tab stops inside `root`, in document order.
 *
 * A named radio group is one stop, as in a browser: the checked radio, or the
 * focused one, or else the first.
 */
export function tabbables(root: HTMLElement): HTMLElement[] {
  const all = Array.from(root.querySelectorAll<HTMLElement>(TABBABLE)).filter((el) =>
    isReachable(el, root),
  );
  const groupStop = new Map<string, HTMLInputElement>();
  for (const el of all) {
    if (!(el instanceof HTMLInputElement) || el.type !== "radio" || !el.name) continue;
    const current = groupStop.get(el.name);
    if (!current || el === document.activeElement || (el.checked && current !== document.activeElement)) {
      groupStop.set(el.name, el);
    }
  }
  return all.filter(
    (el) =>
      !(el instanceof HTMLInputElement && el.type === "radio" && el.name) ||
      groupStop.get(el.name) === el,
  );
}

/**
 * Modal-dialog keyboard behaviour, shared by every dialog in the app (gh #322).
 *
 * Before this, none of the five dialogs did any of it: opening one left focus on
 * the button behind the overlay, Tab walked out into the page the overlay was
 * covering, Escape did nothing, and closing dropped focus on `<body>`. A
 * keyboard user who opened Settings had no way to know they had, and no way out
 * except Tab-hunting for the close button.
 *
 * - **Focus in:** on open, the first Tab stop inside (or the dialog itself) —
 *   unless something inside already took focus via `autoFocus`.
 * - **Trapped:** Tab from the last stop wraps to the first, Shift+Tab from the
 *   first wraps to the last. Only the edges are handled; the browser moves focus
 *   between the stops in between, so the order is still the DOM's.
 * - **Escape closes.** A control that uses Escape itself (Settings' shortcut
 *   recorder) calls `stopPropagation`, and this never sees it.
 * - **Focus returns** to whatever had it when the dialog opened, if that element
 *   still exists and focus has not been deliberately put somewhere else.
 *
 * `active` is "the dialog's DOM is rendered", which is not always `open`:
 * Settings renders nothing until its settings have loaded.
 *
 * The handlers are React props rather than native listeners on purpose. A native
 * listener on the dialog would fire *before* a descendant's React `onKeyDown`
 * (React listens at the root), so the shortcut recorder could not stop an
 * Escape from closing the whole dialog.
 */
export default function useModalDialog(active: boolean, onClose: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  useLayoutEffect(() => {
    onCloseRef.current = onClose;
  });

  useLayoutEffect(() => {
    if (!active) return;
    const node = ref.current;
    const previous = document.activeElement;
    const opener =
      previous instanceof HTMLElement && previous !== document.body && !node?.contains(previous)
        ? previous
        : null;

    if (node && !node.contains(document.activeElement)) {
      (tabbables(node)[0] ?? node).focus();
    }

    return () => {
      const now = document.activeElement;
      const focusLost = !now || now === document.body || (node?.contains(now) ?? false);
      if (opener && opener.isConnected && focusLost) opener.focus();
    };
  }, [active]);

  const onKeyDown = useCallback((e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCloseRef.current();
      return;
    }
    if (e.key !== "Tab") return;
    const node = ref.current;
    if (!node) return;
    const stops = tabbables(node);
    if (stops.length === 0) {
      e.preventDefault();
      node.focus();
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    const at = active ? stops.indexOf(active) : -1;
    // Focus on the dialog box itself (a click on its background, or a dialog
    // with nothing focusable yet) enters at the matching end. Focus on some
    // other element inside that isn't a Tab stop — a `tabIndex={-1}` target
    // focused from code — is left to the browser, which knows where it is in
    // the order better than a list of stops does.
    const onBox = at === -1 && (active === node || !node.contains(active));
    if (e.shiftKey) {
      if (at === 0 || onBox) {
        e.preventDefault();
        stops[stops.length - 1].focus();
      }
    } else if (at === stops.length - 1 || onBox) {
      e.preventDefault();
      stops[0].focus();
    }
  }, []);

  /** Spread onto the dialog box (not the overlay). */
  const dialogProps = {
    ref,
    role: "dialog" as const,
    "aria-modal": true,
    tabIndex: -1,
    onKeyDown,
  };
  return dialogProps;
}
