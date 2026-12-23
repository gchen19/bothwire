import { useState, useEffect, useRef, useCallback, useMemo } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { ArrowDown, Trash } from "@phosphor-icons/react";
import type { AppSettings, HexColorRule } from "./SettingsPanel";
import { readToken } from "../theme";
import useThemeSignal from "../hooks/useThemeSignal";
import useViewerMetrics from "../hooks/useViewerMetrics";

interface HexEntryJson {
  direction: string;
  offset: number;
  hex: string;
  /** Sixteen characters, padded with spaces, between two bars, as the CLI prints it. */
  ascii: string;
  timestamp: number;
}

interface HexDumpResponse {
  entries: HexEntryJson[];
  total_entries: number;
  rx_bytes: number;
  tx_bytes: number;
}

interface HexViewProps {
  visible: boolean;
  /** When true, polls router_hex_dump instead of hex_dump */
  routerMode?: boolean;
  /** The session to show and clear; the router has none. */
  sessionId?: string | null;
}

/**
 * Maximum hex rows retained in the frontend. The backend ring buffer caps at
 * 50k; we mirror that so a long high-baud session can't grow the UI array (and
 * memory) without bound. Older rows scroll off — the log file keeps everything.
 */
const MAX_HEX_ROWS = 50_000;

/**
 * Fixed pixel height of one `.hex-row` (kept in sync with the `.hex-row` rule in
 * styles.css). Used to window the list so only on-screen rows are mounted in the
 * DOM regardless of how many thousands of rows exist.
 */
/**
 * Fallback row height, used only before the first measurement. The live value
 * comes from `useViewerMetrics`, because the row must track the font size or
 * virtualisation mis-positions every row past the first screen (gh #237).
 */
const ROW_HEIGHT_FALLBACK = 20;

/** Extra rows rendered above/below the viewport to avoid blank edges on scroll. */
const OVERSCAN = 20;

/**
 * Resolve a custom coloring rule for a byte value.
 * The narrowest matching rule wins (single-value rules beat ranges); ties break
 * to the earliest rule in the list — mirrors the Rust `resolve_hex_color`.
 * Returns null when no rule matches so the caller falls back to the palette.
 */
function resolveColorRule(val: number, rules: HexColorRule[]): string | null {
  let best: HexColorRule | null = null;
  let bestWidth = Infinity;
  for (const r of rules) {
    const lo = Math.min(r.start, r.end);
    const hi = Math.max(r.start, r.end);
    if (val >= lo && val <= hi) {
      const width = hi - lo;
      if (width < bestWidth) {
        best = r;
        bestWidth = width;
      }
    }
  }
  return best ? best.color : null;
}

/** Default byte palette (matching Swift LogPalette.byteColor()). Resolved from
 *  theme tokens at runtime so it tracks dark/light (gh #104); fallbacks are the
 *  dark-theme values for environments without a stylesheet (unit tests). */
interface BytePalette {
  fg: string;
  printable: string;
  control: string;
  high: string;
}

function bytePalette(): BytePalette {
  return {
    fg: readToken("--fg", "#f0f0f0"),
    printable: readToken("--hex-printable", "#55D4FF"),
    control: readToken("--hex-control", "#FF5555"),
    high: readToken("--hex-high", "#FFFF55"),
  };
}

/**
 * Per-byte color: a matching user rule first, otherwise the default palette.
 */
function byteColor(hexPair: string, rules: HexColorRule[], palette: BytePalette): string {
  const val = parseInt(hexPair, 16);
  if (isNaN(val)) return palette.fg;
  const custom = resolveColorRule(val, rules);
  if (custom) return custom;
  if (val >= 0x20 && val <= 0x7e) return palette.printable; // printable → cyan
  if (val < 0x20 || val === 0x7f) return palette.control; // control → red
  return palette.high; // high bytes → yellow
}

export default function HexView({ visible, routerMode, sessionId }: HexViewProps) {
  const { t } = useTranslation();
  const [entries, setEntries] = useState<HexEntryJson[]>([]);
  const [autoScroll, setAutoScroll] = useState(true);
  const [byteCounts, setByteCounts] = useState({ rx: 0, tx: 0 });
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const [colorRules, setColorRules] = useState<HexColorRule[]>([]);
  const themeSignal = useThemeSignal();
  // Re-resolve the byte palette from CSS tokens whenever the theme changes.
  const palette = useMemo(() => bytePalette(), [themeSignal]);
  const metrics = useViewerMetrics();
  const scrollRef = useRef<HTMLDivElement>(null);
  const fetchIndexRef = useRef(0);

  // Load user-configurable byte coloring rules whenever the view becomes visible.
  useEffect(() => {
    if (!visible) return;
    invoke<AppSettings>("get_settings")
      .then((s) => setColorRules(s?.hex_color_rules ?? []))
      .catch(() => {});
  }, [visible]);

  // Poll for new hex data
  useEffect(() => {
    if (!visible) return;

    // One request at a time. The cursor only advances when a response lands,
    // so a tick that fires while one is still in flight would ask for the same
    // rows again — and a response slower than the 200 ms interval is exactly
    // what a large backlog produces (opening the pane on a long session, or a
    // burst). Each duplicate response then appends the same rows and costs
    // another multi-megabyte parse, which makes the next one slower still: the
    // requests pile up faster than they drain and the webview stops answering
    // (gh #305).
    let inFlight = false;
    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const sinceIndex = fetchIndexRef.current;
        const resp = await (routerMode
          ? invoke<HexDumpResponse>("router_hex_dump", { sinceIndex })
          : invoke<HexDumpResponse>("hex_dump", { sinceIndex, sessionId }));
        // Byte totals come straight from the backend counters (O(1)) instead of
        // re-scanning the whole row array on every render.
        setByteCounts({ rx: resp.rx_bytes, tx: resp.tx_bytes });
        if (resp.entries.length > 0) {
          setEntries((prev) => {
            const next = [...prev, ...resp.entries];
            // Cap retained rows so a long session can't grow without bound.
            return next.length > MAX_HEX_ROWS
              ? next.slice(next.length - MAX_HEX_ROWS)
              : next;
          });
          fetchIndexRef.current = resp.total_entries;
        }
      } catch {
        // Not connected or command not available — ignore
      } finally {
        inFlight = false;
      }
    };

    // Initial fetch
    poll();
    const interval = setInterval(poll, 200);
    return () => clearInterval(interval);
  }, [visible, routerMode, sessionId]);

  // Track the scroll viewport height so we can window the row list.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => setViewportH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [visible]);

  // Auto-scroll to bottom
  useEffect(() => {
    if (autoScroll && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [entries, autoScroll]);

  const handleClear = useCallback(async () => {
    if (routerMode) {
      // The router's bytes belong to its traffic log, which has its own Clear.
      // Only empty the pane, and carry on from here. `hex_clear` is about a
      // terminal session, so from here it would wipe another device's data.
      setEntries([]);
      return;
    }
    try {
      await invoke("hex_clear", { sessionId });
      setEntries([]);
      setByteCounts({ rx: 0, tx: 0 });
      fetchIndexRef.current = 0;
    } catch {
      // ignore
    }
  }, [routerMode, sessionId]);

  if (!visible) return null;

  // Windowing: only mount the rows visible in the viewport (plus overscan).
  // When the viewport height is unknown (0 — e.g. before layout, or under
  // jsdom in tests), fall back to rendering every row so behavior is unchanged.
  const total = entries.length;
  // Live row height: it must track the viewer font size, or the virtual list
  // mis-positions every row past the first screen (gh #237).
  const rowHeight = metrics.hexRow || ROW_HEIGHT_FALLBACK;
  const virtualize = viewportH > 0;
  const startIdx = virtualize
    ? Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN)
    : 0;
  const endIdx = virtualize
    ? Math.min(total, Math.ceil((scrollTop + viewportH) / rowHeight) + OVERSCAN)
    : total;
  const visibleEntries = virtualize ? entries.slice(startIdx, endIdx) : entries;
  const padTop = startIdx * rowHeight;
  const padBottom = (total - endIdx) * rowHeight;

  return (
    <div
      className="hex-view"
      data-testid="hex-view"
      style={
        {
          "--viewer-font-size": `${metrics.fontSize}px`,
          "--hex-row-height": `${rowHeight}px`,
        } as React.CSSProperties
      }
    >
      <div className="hex-view-toolbar">
        <span className="hex-view-title">
          <span className="hex-rx-dot" title="RX">● RX</span>
          {" "}
          <span className="hex-tx-dot" title="TX">● TX</span>
        </span>
        <div className="hex-view-actions">
          <button
            className={`hex-view-btn ${autoScroll ? "active" : ""}`}
            onClick={() => setAutoScroll(!autoScroll)}
            aria-pressed={autoScroll}
            title={autoScroll ? t("hexView.autoScrollOn") : t("hexView.autoScrollOff")}
            aria-label={t("hexView.autoScroll")}
            data-testid="hex-autoscroll-toggle"
          >
            <ArrowDown size={12} />
          </button>
          <button
            className="hex-view-btn"
            onClick={handleClear}
            title={t("hexView.clearTitle")}
            aria-label={t("hexView.clearTitle")}
            data-testid="hex-clear-btn"
          >
            <Trash size={12} />
          </button>
        </div>
      </div>
      <div
        className="hex-view-content"
        ref={scrollRef}
        data-testid="hex-view-content"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        {entries.length === 0 ? (
          <div className="hex-view-empty">{t("hexView.noData")}</div>
        ) : (
          <>
            {padTop > 0 && <div style={{ height: padTop }} aria-hidden="true" />}
            {visibleEntries.map((entry, i) => {
              const idx = startIdx + i;
              const hexPairs = entry.hex.split(" ").filter(Boolean);
              // Build hex with padding to 16 bytes
              const padCount = 16 - hexPairs.length;
              return (
                <div className="hex-row" key={idx}>
                  <span
                    className={`hex-dir ${
                      entry.direction === "TX" ? "hex-dir-tx" : "hex-dir-rx"
                    }`}
                    data-testid="hex-direction"
                  >
                    {entry.direction}
                  </span>
                  <span className="hex-offset" data-testid="hex-offset">
                    {entry.offset.toString(16).toUpperCase().padStart(8, "0")}
                  </span>
                  <span className="hex-bytes" data-testid="hex-bytes">
                    {hexPairs.map((pair, i) => (
                      <span key={i} style={{ color: byteColor(pair, colorRules, palette) }}>{pair} </span>
                    ))}
                    {padCount > 0 && <span style={{ visibility: "hidden" }}>{"   ".repeat(padCount)}</span>}
                  </span>
                  <span className="hex-ascii" data-testid="hex-ascii">
                    <span className="hex-ascii-separator">|</span>
                    {entry.ascii.slice(1, -1)}
                    <span className="hex-ascii-separator">|</span>
                  </span>
                </div>
              );
            })}
            {padBottom > 0 && <div style={{ height: padBottom }} aria-hidden="true" />}
          </>
        )}
      </div>
      <div className="hex-view-footer">
        <span>{t("hexView.bytesTotal", { total: byteCounts.rx + byteCounts.tx })}</span>
        <span className="hex-rx-dot">RX: {byteCounts.rx}</span>
        <span className="hex-tx-dot">TX: {byteCounts.tx}</span>
      </div>
    </div>
  );
}
