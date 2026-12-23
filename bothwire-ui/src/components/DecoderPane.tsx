import { useState, useEffect, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import {
  ArrowDown,
  Trash,
  MagnifyingGlass,
  CaretRight,
  CaretDown,
  Waveform,
} from "@phosphor-icons/react";
import { readToken } from "../theme";
import useThemeSignal from "../hooks/useThemeSignal";
import useViewerMetrics from "../hooks/useViewerMetrics";
import { fixedWindow, variableWindow, type WindowSlice } from "../virtualWindow";

interface DecodedField {
  name: string;
  value: string;
}

interface DecodedMessage {
  /** The message's number in its session, never used twice. */
  index: number;
  decoder_name: string;
  summary: string;
  raw: string;
  fields: DecodedField[];
  direction: "tx" | "rx";
  timestamp: number;
  color: string;
}

interface DecoderInfo {
  id: string;
  name: string;
  enabled: boolean;
}

interface DecoderPaneProps {
  routerMode?: boolean;
  /** The session whose decoders to show and toggle; the router has none. */
  sessionId?: string | null;
}

/**
 * Cap retained decoded messages in the UI so a long high-baud session can't grow
 * the array (and DOM) without bound. Older messages scroll off; the backend
 * engine and any session log keep the full history.
 */
const MAX_DECODER_MESSAGES = 10_000;

/**
 * Fixed pixel height of one collapsed message row: the 23px
 * `.decoder-message-header` plus the 1px `.decoder-message` border-bottom
 * (kept in sync with styles.css). Used to window the list so only on-screen
 * rows are mounted regardless of how many thousands of messages exist.
 */
const COLLAPSED_ROW_HEIGHT_FALLBACK = 24;

/** Vertical padding of the `.decoder-fields` block (2px top + 4px bottom). */
const FIELDS_VPAD = 6;

/** Estimated height of one `.decoder-field` line (10px font x 1.6 line-height). */
const FIELD_ROW_HEIGHT_FALLBACK = 16;

/** Extra rows rendered above/below the viewport to avoid blank edges on scroll. */
const OVERSCAN = 20;

export default function DecoderPane({ routerMode, sessionId }: DecoderPaneProps) {
  const { t } = useTranslation();
  // Re-render (and thus rebuild colorMap from tokens) on theme change.
  useThemeSignal();
  const metrics = useViewerMetrics();
  const [messages, setMessages] = useState<DecodedMessage[]>([]);
  const [decoders, setDecoders] = useState<DecoderInfo[]>([]);
  const [autoScroll, setAutoScroll] = useState(true);
  const [searchText, setSearchText] = useState("");
  const [expandedMessages, setExpandedMessages] = useState<Set<string>>(new Set());
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const nextIndexRef = useRef(0);
  const clearsRef = useRef(0);
  // Measured pixel heights of expanded rows (keyed by messageKey). Expanded
  // rows have variable height (field count, wrapped values), so the estimate
  // from field count is replaced by the real DOM height once rendered.
  const measuredHeightsRef = useRef<Map<string, number>>(new Map());
  const [, setMeasureTick] = useState(0);

  // Fetch decoder list on mount, refresh on decoders-changed event from
  // the backend (fired on import/delete), and keep a 5s safety poll.
  useEffect(() => {
    const fetchDecoders = async () => {
      try {
        const list = await (routerMode
          ? invoke<DecoderInfo[]>("router_decoder_list")
          : invoke<DecoderInfo[]>("decoder_list", { sessionId }));
        setDecoders(list);
      } catch {
        // not connected
      }
    };
    fetchDecoders();
    const interval = setInterval(fetchDecoders, 5000);

    let unlisten: UnlistenFn | undefined;
    listen("decoders-changed", () => {
      fetchDecoders();
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      clearInterval(interval);
      if (unlisten) unlisten();
    };
  }, [routerMode, sessionId]);

  // Poll for decoded messages
  useEffect(() => {
    // One request at a time — a tick that fires mid-request would fetch the
    // same messages again. See the same guard in HexView (gh #305).
    let inFlight = false;
    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      const clears = clearsRef.current;
      try {
        const page = { since: nextIndexRef.current, limit: 200 };
        const msgs = await (routerMode
          ? invoke<DecodedMessage[]>("router_decoder_messages", page)
          : invoke<DecodedMessage[]>("decoder_messages", { ...page, sessionId }));
        // Read before a Clear: it may hold what was cleared.
        if (clears !== clearsRef.current) return;
        if (msgs.length > 0) {
          setMessages((prev) => {
            const next = [...prev, ...msgs];
            return next.length > MAX_DECODER_MESSAGES
              ? next.slice(next.length - MAX_DECODER_MESSAGES)
              : next;
          });
          nextIndexRef.current = msgs[msgs.length - 1].index + 1;
        }
      } catch {
        // not connected
      } finally {
        inFlight = false;
      }
    };

    poll();
    const interval = setInterval(poll, 500);
    return () => clearInterval(interval);
  }, [routerMode, sessionId]);

  // Track the scroll viewport height so we can window the message list.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => setViewportH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Auto-scroll
  useEffect(() => {
    if (autoScroll && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [messages, autoScroll]);

  const handleClear = useCallback(async () => {
    try {
      await (routerMode
        ? invoke("router_decoder_clear")
        : invoke("decoder_clear", { sessionId }));
      clearsRef.current += 1;
      nextIndexRef.current = 0; // the backend has only newer ones
      setMessages([]);
    } catch {
      // ignore
    }
  }, [routerMode, sessionId]);

  const handleToggleDecoder = useCallback(async (decoder: DecoderInfo) => {
    try {
      const { id } = decoder;
      if (routerMode) {
        await invoke(decoder.enabled ? "router_decoder_disable" : "router_decoder_enable", { id });
      } else {
        await invoke(decoder.enabled ? "decoder_disable" : "decoder_enable", { id, sessionId });
      }
      setDecoders((prev) =>
        prev.map((d) =>
          d.id === decoder.id ? { ...d, enabled: !d.enabled } : d
        )
      );
    } catch {
      // ignore
    }
  }, [routerMode, sessionId]);

  // Identify a message by its number, not its position in the filtered/capped
  // array — a search filter or the MAX_DECODER_MESSAGES front-trim shifts
  // positions, so expand state keyed by them would mark the wrong rows expanded.
  const messageKey = (m: DecodedMessage): string => String(m.index);

  const toggleExpand = useCallback((key: string) => {
    setExpandedMessages((prev) => {
      const next = new Set(prev);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.add(key);
      }
      return next;
    });
  }, []);

  const formatTime = (ts: number): string => {
    const d = new Date(ts);
    const h = d.getHours().toString().padStart(2, "0");
    const m = d.getMinutes().toString().padStart(2, "0");
    const s = d.getSeconds().toString().padStart(2, "0");
    const ms = d.getMilliseconds().toString().padStart(3, "0");
    return `${h}:${m}:${s}.${ms}`;
  };

  // Decoder ANSI-color names → concrete colors, resolved from theme tokens so
  // they track dark/light (gh #104). `themeSignal` forces a re-read on switch.
  const colorMap: Record<string, string> = {
    cyan: readToken("--accent", "#4ec9b0"),
    green: readToken("--syntax-comment", "#6a9955"),
    yellow: readToken("--syntax-function", "#dcdcaa"),
    red: readToken("--syntax-error", "#f44747"),
    blue: readToken("--info-blue", "#569cd6"),
    magenta: readToken("--syntax-keyword", "#c586c0"),
    white: readToken("--fg", "#f0f0f0"),
  };

  const filteredMessages = searchText
    ? messages.filter(
        (m) =>
          m.summary.toLowerCase().includes(searchText.toLowerCase()) ||
          m.decoder_name.toLowerCase().includes(searchText.toLowerCase()) ||
          m.raw.toLowerCase().includes(searchText.toLowerCase())
      )
    : messages;

  /**
   * Height of one row for windowing: collapsed rows are a fixed height;
   * expanded rows use the measured DOM height when available, otherwise an
   * estimate from the field count.
   *
   * The heights track the viewer font size (gh #237) — a row that stays 24px
   * while its type grows makes the virtual list mis-position everything past
   * the first screen.
   */
  const collapsedRowH = metrics.decoderRow || COLLAPSED_ROW_HEIGHT_FALLBACK;
  const fieldRowH = metrics.decoderFieldRow || FIELD_ROW_HEIGHT_FALLBACK;
  const rowHeight = (m: DecodedMessage, key: string): number => {
    if (m.fields.length === 0 || !expandedMessages.has(key)) {
      return collapsedRowH;
    }
    return (
      measuredHeightsRef.current.get(key) ??
      collapsedRowH + FIELDS_VPAD + m.fields.length * fieldRowH
    );
  };

  /** Ref callback that records the real height of an expanded row. */
  const measureRow = (key: string) => (el: HTMLDivElement | null) => {
    if (!el) return;
    const h = el.offsetHeight;
    if (h > 0 && measuredHeightsRef.current.get(key) !== h) {
      measuredHeightsRef.current.set(key, h);
      // Re-render so spacer math picks up the corrected height.
      setMeasureTick((t) => t + 1);
    }
  };

  // Windowing: only mount the rows visible in the viewport (plus overscan).
  // Fast path — no expanded rows — is pure fixed-height division; with
  // expanded rows the per-row heights feed a prefix-sum window. When the
  // viewport height is unknown (0 — before layout, or under jsdom in tests)
  // both fall back to rendering every row so behavior is unchanged.
  const total = filteredMessages.length;
  let slice: WindowSlice;
  if (expandedMessages.size === 0) {
    slice = fixedWindow(total, collapsedRowH, scrollTop, viewportH, OVERSCAN);
  } else {
    const heights = filteredMessages.map((m) => rowHeight(m, messageKey(m)));
    slice = variableWindow(heights, scrollTop, viewportH, OVERSCAN);
  }
  const visibleMessages = filteredMessages.slice(slice.start, slice.end);

  return (
    <div
      className="decoder-pane"
      data-testid="decoder-pane"
      style={
        {
          "--viewer-font-size": `${metrics.fontSize}px`,
          "--decoder-row-height": `${collapsedRowH}px`,
          "--decoder-field-row-height": `${fieldRowH}px`,
        } as React.CSSProperties
      }
    >
      <div className="decoder-pane-toolbar">
        <div className="decoder-pane-toolbar-left">
          <Waveform size={14} className="decoder-pane-icon" />
          <span className="decoder-pane-title">{t("decoderPane.title")}</span>
          {decoders.length > 0 && (
            <select
              className="decoder-select"
              /* No visible label here — the pane's title is the heading, not a
                 field label, and a compact toolbar has no room for one. This is
                 the case `aria-label` is for; the placeholder option ("Toggle…")
                 is not announced as a name (gh #272). */
              aria-label={t("decoderPane.toggleDecoders")}
              data-testid="decoder-selector"
              onChange={(e) => {
                const decoder = decoders.find((d) => d.id === e.target.value);
                if (decoder) handleToggleDecoder(decoder);
              }}
              value=""
            >
              <option value="" disabled>
                {t("decoderPane.toggle")}
              </option>
              {decoders.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.enabled ? "✓" : "✗"} {d.name}
                </option>
              ))}
            </select>
          )}
        </div>
        <div className="decoder-pane-toolbar-right">
          <div className="decoder-search-wrapper">
            <MagnifyingGlass size={12} className="decoder-search-icon" />
            <input
              type="text"
              className="decoder-search"
              placeholder={t("decoderPane.searchPlaceholder")}
              value={searchText}
              onChange={(e) => setSearchText(e.target.value)}
              data-testid="decoder-search"
            />
          </div>
          <button
            className={`hex-view-btn ${autoScroll ? "active" : ""}`}
            onClick={() => setAutoScroll(!autoScroll)}
            aria-pressed={autoScroll}
            title={autoScroll ? t("decoderPane.autoScrollOn") : t("decoderPane.autoScrollOff")}
            aria-label={t("decoderPane.autoScroll")}
            data-testid="decoder-autoscroll-toggle"
          >
            <ArrowDown size={12} />
          </button>
          <button
            className="hex-view-btn"
            onClick={handleClear}
            title={t("decoderPane.clearMessages")}
            aria-label={t("decoderPane.clearMessages")}
            data-testid="decoder-clear-btn"
          >
            <Trash size={12} />
          </button>
        </div>
      </div>
      <div
        className="decoder-pane-content"
        ref={scrollRef}
        data-testid="decoder-pane-content"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        {filteredMessages.length === 0 ? (
          <div className="decoder-pane-empty">
            {messages.length === 0 ? t("decoderPane.noMessages") : t("decoderPane.noMatches")}
          </div>
        ) : (
          <>
          {slice.padTop > 0 && <div style={{ height: slice.padTop }} aria-hidden="true" />}
          {visibleMessages.map((msg, i) => {
            const idx = slice.start + i;
            const key = messageKey(msg);
            const isExpanded = expandedMessages.has(key);
            const msgColor = colorMap[msg.color] || colorMap.white;
            return (
              <div
                className="decoder-message"
                key={`${key}-${idx}`}
                data-testid="decoder-message"
                ref={isExpanded && msg.fields.length > 0 ? measureRow(key) : undefined}
              >
                <div
                  className="decoder-message-header"
                  onClick={() => msg.fields.length > 0 && toggleExpand(key)}
                  style={{ cursor: msg.fields.length > 0 ? "pointer" : "default" }}
                >
                  {msg.fields.length > 0 && (
                    <span className="decoder-expand-icon">
                      {isExpanded ? <CaretDown size={10} /> : <CaretRight size={10} />}
                    </span>
                  )}
                  <span
                    className={`decoder-dir ${msg.direction === "tx" ? "hex-dir-tx" : "hex-dir-rx"}`}
                    data-testid="decoder-direction"
                  >
                    {msg.direction.toUpperCase()}
                  </span>
                  <span className="decoder-timestamp">
                    {formatTime(msg.timestamp)}
                  </span>
                  <span className="decoder-name" style={{ color: msgColor }} data-testid="decoder-name">
                    [{msg.decoder_name}]
                  </span>
                  <span className="decoder-summary" data-testid="decoder-summary">
                    {msg.summary}
                  </span>
                </div>
                {isExpanded && msg.fields.length > 0 && (
                  <div className="decoder-fields" data-testid="decoder-fields">
                    {msg.fields.map((f, fi) => (
                      <div className="decoder-field" key={fi}>
                        <span className="decoder-field-name">{f.name}:</span>
                        <span className="decoder-field-value">{f.value}</span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            );
          })}
          {slice.padBottom > 0 && <div style={{ height: slice.padBottom }} aria-hidden="true" />}
          </>
        )}
      </div>
    </div>
  );
}
