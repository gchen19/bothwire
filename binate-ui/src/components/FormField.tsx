import type { ReactNode } from "react";

interface FormFieldProps {
  /** Visible label text. Always rendered — this is not an `aria-label` shim. */
  label: string;
  /** `id` of the control this labels. Required: the association is the point. */
  htmlFor: string;
  /** Optional help text under the control. */
  hint?: string;
  /** How many grid columns to occupy inside a `.form-grid` (default 1). */
  span?: number;
  /**
   * A button that belongs to this field (a refresh, a browse…), rendered on the
   * **label line** rather than beside the control.
   *
   * Beside the control it steals width from that one input, which is how the
   * connection dialog ended up with two right edges — Port stopped 33px short
   * of the five fields under it (gh #241).
   */
  action?: ReactNode;
  children: ReactNode;
}

/**
 * One labelled form field (gh #241, gh #272).
 *
 * Three surfaces — the connection dialog, the Modbus panel and Settings — each
 * invented their own field markup, casing and widths. This is the one row they
 * share, so a fourth panel can't invent a fifth style.
 *
 * `htmlFor` is required rather than optional. Twenty-four controls across the
 * app had no programmatic name at all: a screen reader announced them as bare
 * "combo box", and the visible text sat in a sibling element that was never
 * associated with anything. Making the association impossible to omit is what
 * stops that coming back — and it is also what makes clicking a label focus its
 * control, which none of these forms did.
 *
 * A real `<label>` rather than an `aria-label`, wherever text is already on
 * screen: duplicating the string into an attribute is how the two drift apart,
 * and only one of them is what sighted users read.
 */
export default function FormField({
  label,
  htmlFor,
  hint,
  span,
  action,
  children,
}: FormFieldProps) {
  return (
    <div
      className="form-field"
      style={span && span > 1 ? { gridColumn: `span ${span}` } : undefined}
    >
      <div className="form-field-header">
        <label className="form-field-label" htmlFor={htmlFor}>
          {label}
        </label>
        {action}
      </div>
      {children}
      {hint && <span className="form-field-hint">{hint}</span>}
    </div>
  );
}

/**
 * A labelled group of controls that no single `<label>` can name — a pair of
 * checkboxes, a stepper, a radio set.
 *
 * `<fieldset>` + `<legend>` rather than a `<div>` with a heading: it is the one
 * construct that actually associates a name with a *set* of controls, and
 * without it the router tab's two flow-control checkboxes were announced with
 * no indication of what they belonged to (gh #241, gh #272).
 */
export function FormFieldGroup({
  label,
  span,
  children,
}: {
  label: string;
  span?: number;
  children: ReactNode;
}) {
  return (
    <fieldset
      className="form-field form-fieldset"
      style={span && span > 1 ? { gridColumn: `span ${span}` } : undefined}
    >
      <legend className="form-field-label">{label}</legend>
      {children}
    </fieldset>
  );
}
