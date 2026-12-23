import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { DotsThree } from "@phosphor-icons/react";
import useAnchoredPopover from "../hooks/useAnchoredPopover";

interface ToolbarOverflowProps {
  /** Rows to show inside the menu. Wrap each in `<ToolbarOverflowRow>`. */
  children: React.ReactNode;
  /** Accessible name for the trigger; defaults to "More controls". */
  label?: string;
  "data-testid"?: string;
}

/**
 * The `⋯` end of the toolbar's three tiers (gh #239).
 *
 * Deliberately **not** `role="menu"`. A menu's children are `menuitem`s, and
 * half of what belongs here is a form control — a `<select>` for line ending, a
 * stepper for font size. Announcing a `<select>` as a menu item takes away the
 * combobox semantics a screen-reader user needs to operate it. This is a
 * non-modal popover (`role="dialog"` with a name), which is what it actually
 * is: a small panel of controls anchored to a button.
 *
 * Focus is moved to the first control on open and returned to the trigger on
 * close, so the overflow is reachable and escapable from the keyboard — one of
 * the acceptance criteria, and the reason controls may be moved here at all
 * rather than dropped.
 */
export default function ToolbarOverflow({
  children,
  label,
  "data-testid": testId = "toolbar-overflow",
}: ToolbarOverflowProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const panelId = useId();
  const name = label ?? t("toolbar.moreControls");
  useAnchoredPopover(open, buttonRef, panelRef, "end");

  const close = useCallback(
    (returnFocus: boolean) => {
      setOpen(false);
      if (returnFocus) buttonRef.current?.focus();
    },
    [],
  );

  // Outside click and Escape. Escape returns focus to the trigger; an outside
  // click does not, because the user has already chosen where to go.
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (panelRef.current?.contains(target) || buttonRef.current?.contains(target)) return;
      close(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        close(true);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, close]);

  // Move focus in on open. Without this the panel opens "somewhere else" for a
  // keyboard user — the trigger keeps focus and Tab walks past the panel into
  // the rest of the page.
  useEffect(() => {
    if (!open) return;
    const first = panelRef.current?.querySelector<HTMLElement>(
      'button, select, input, [tabindex]:not([tabindex="-1"])',
    );
    first?.focus();
  }, [open]);

  return (
    <div className="toolbar-overflow">
      <button
        ref={buttonRef}
        className={`toolbar-btn toolbar-overflow-btn ${open ? "active" : ""}`}
        onClick={() => setOpen((v) => !v)}
        // Enter and Space open it as any button does; ArrowDown too, which is
        // what a keyboard user reaches for on a control that drops a panel
        // (gh #322).
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" && !open) {
            e.preventDefault();
            setOpen(true);
          }
        }}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        aria-label={name}
        title={name}
        data-testid={testId}
      >
        <DotsThree size={16} weight="bold" />
      </button>
      {open && (
        <div
          ref={panelRef}
          id={panelId}
          className="toolbar-overflow-panel"
          role="dialog"
          aria-label={name}
          data-testid={`${testId}-panel`}
        >
          {children}
        </div>
      )}
    </div>
  );
}

/**
 * One labelled row inside the overflow. The label is a real `<label>` when it
 * names a single control (`htmlFor`), and plain text when it heads a cluster
 * like the font-size stepper, which has no one control to point at.
 */
export function ToolbarOverflowRow({
  label,
  htmlFor,
  children,
}: {
  label: string;
  htmlFor?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="toolbar-overflow-row">
      {htmlFor ? (
        <label className="toolbar-overflow-label" htmlFor={htmlFor}>
          {label}
        </label>
      ) : (
        <span className="toolbar-overflow-label">{label}</span>
      )}
      <div className="toolbar-overflow-control">{children}</div>
    </div>
  );
}
