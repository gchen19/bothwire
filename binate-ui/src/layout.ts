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
