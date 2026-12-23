import { useEffect, useState } from "react";
import {
  decoderFieldRowHeight,
  decoderRowHeight,
  hexRowHeight,
  viewerFontSize,
} from "../layout";

/** Fired by `App` whenever the terminal font size changes (gh #237). */
export const FONT_SIZE_EVENT = "bothwire-font-size";

/** Default terminal font size, mirroring `AppSettings::default()`. */
const DEFAULT_TERMINAL_FONT = 14;

export interface ViewerMetrics {
  /** Type size for hex/decoder content, in px. */
  fontSize: number;
  /** Virtualised row heights, which must track the type or the list mis-positions. */
  hexRow: number;
  decoderRow: number;
  decoderFieldRow: number;
}

function read(): ViewerMetrics {
  // The live value comes from the `--terminal-font-size` custom property App
  // writes, for the same reason `readToken` exists: one runtime source of
  // truth that both CSS and JS can see.
  let terminal = DEFAULT_TERMINAL_FONT;
  if (typeof document !== "undefined" && typeof getComputedStyle === "function") {
    const raw = getComputedStyle(document.documentElement)
      .getPropertyValue("--terminal-font-size")
      .trim();
    const parsed = parseFloat(raw);
    if (!Number.isNaN(parsed) && parsed > 0) terminal = parsed;
  }
  const fontSize = viewerFontSize(terminal);
  return {
    fontSize,
    hexRow: hexRowHeight(fontSize),
    decoderRow: decoderRowHeight(fontSize),
    decoderFieldRow: decoderFieldRowHeight(fontSize),
  };
}

/**
 * Type size and row heights for the hex and decoder panes, derived from the one
 * `font_size` setting and refreshed when it changes (gh #237).
 *
 * The stepper sits above all three viewers but used to resize only the terminal.
 * Row heights ride along because both panes virtualise on a fixed row height —
 * growing the type without the row makes every row past the first screen land
 * in the wrong place.
 */
export default function useViewerMetrics(): ViewerMetrics {
  const [metrics, setMetrics] = useState<ViewerMetrics>(read);
  useEffect(() => {
    const onChange = () => setMetrics(read());
    window.addEventListener(FONT_SIZE_EVENT, onChange);
    return () => window.removeEventListener(FONT_SIZE_EVENT, onChange);
  }, []);
  return metrics;
}
