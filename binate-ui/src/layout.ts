// Layout constants shared between the CSS and the components that size panes.
//
// These exist because two mechanisms constrain the same edge and must agree:
// `ResizableSplitter`'s drag limits (inline styles, TypeScript) and the panes'
// own `min-width` (styles.css). If the splitter can drag a pane narrower than
// the pane's CSS minimum, the pane overflows its wrapper instead of stopping —
// which is one of the ways gh #235's clipping showed up.
//
// `src/__tests__/layoutConstants.test.ts` parses styles.css and fails if the
// two drift apart.

/**
 * Narrowest a hex or decoder pane may become, in px.
 *
 * Sized to the decoder toolbar's floor: below this its controls have no shrink
 * left and start clipping. Mirrored by `--pane-min-width` in `styles.css`.
 */
export const PANE_MIN_WIDTH = 160;

/**
 * Default height (px) of the script panel, before the user drags it.
 *
 * Was `height: 260px` on `.script-panel-wrap`; now that the splitter owns the
 * size, an unset value would mean "no size" and split the area in half — which
 * it did, at 13.5% of the screen (gh #238).
 */
export const SCRIPT_PANEL_DEFAULT_HEIGHT = 260;

// ── Viewer sizing (gh #237) ─────────────────────────────────────────────────
//
// The toolbar's font-size stepper sat above the terminal, the hex pane and the
// decoder pane but resized only the terminal — the other two hard-coded their
// type. Its placement promised global scope; its effect was one pane.
//
// Everything below is derived from the one `font_size` setting rather than
// stored separately, and the ratios are chosen so the **defaults are unchanged**:
// at the default 14px terminal the viewers still render at 12px with 20/24/16px
// rows, exactly as before. This fixes the control's scope without redesigning
// the panes' density.
//
// The row heights matter as much as the type: both panes virtualise with a
// fixed row height, so a font that grows while the row does not makes the
// virtual list mis-position every row after the first screen.

/** Viewer type is two points smaller than the terminal's. 14 -> 12 today. */
export const VIEWER_FONT_DELTA = -2;

/** Hex/decoder content size for a given terminal font size. */
export function viewerFontSize(terminalPx: number): number {
  return Math.max(8, Math.round(terminalPx) + VIEWER_FONT_DELTA);
}

/**
 * Row heights, as multiples of the viewer font size. The constants are today's
 * pixel values over today's 12px viewer font, so `viewerFontSize(14)` reproduces
 * them exactly.
 */
export const HEX_ROW_RATIO = 20 / 12;
export const DECODER_ROW_RATIO = 24 / 12;
export const DECODER_FIELD_ROW_RATIO = 16 / 12;

export function hexRowHeight(viewerPx: number): number {
  return Math.round(viewerPx * HEX_ROW_RATIO);
}
export function decoderRowHeight(viewerPx: number): number {
  return Math.round(viewerPx * DECODER_ROW_RATIO);
}
export function decoderFieldRowHeight(viewerPx: number): number {
  return Math.round(viewerPx * DECODER_FIELD_ROW_RATIO);
}
