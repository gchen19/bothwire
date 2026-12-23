import { useState, useEffect, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import {
  ArrowDown,
  ArrowsLeftRight,
  MagnifyingGlass,
} from "@phosphor-icons/react";
import HexView from "./HexView";
import DecoderPane from "./DecoderPane";
import ResizableSplitter from "./ResizableSplitter";
import RouterStatusBar from "./RouterStatusBar";
import type { RouterStatusData } from "./RouterStatusBar";
import AlertBanner from "./AlertBanner";
import SegmentedControl from "./SegmentedControl";
import { fixedWindow } from "../virtualWindow";

interface TrafficEntry {
  direction: string;
  data: number[];
  timestamp: number;
  index: number;
}

// Use RouterStatusData from RouterStatusBar (extended with per-port config/modem)
type RouterStatus = RouterStatusData;

interface RouterViewProps {
  visible: boolean;
  showHex: boolean;
  showDecoder: boolean;
}

/**
 * Fixed pixel height of one `.router-traffic-table` body row (kept in sync
 * with the `td` height rule in styles.css). Used to window the traffic log so
 * only on-screen rows are mounted regardless of how many thousands exist.
 */
const TRAFFIC_ROW_HEIGHT = 20;

/** Extra rows rendered above/below the viewport to avoid blank edges on
 *  scroll. Also absorbs the sticky ~20px `thead` offset that the simple
 *  scrollTop → row-index division does not model. */
const OVERSCAN = 20;

/**
 * How close to the bottom still counts as "following" when deciding whether a
 * scroll should re-arm auto-scroll.
 *
 * Not zero: sub-pixel rounding and a row appended between the scroll event and
 * the measurement both leave a couple of pixels, and an exact test would then
 * refuse to resume no matter how far down the user dragged.
 */
const AUTOSCROLL_BOTTOM_SLACK = 4;

function formatTimestamp(ts: number): string {
  const date = new Date(ts * 1000);
  const h = date.getHours().toString().padStart(2, "0");
  const m = date.getMinutes().toString().padStart(2, "0");
  const s = date.getSeconds().toString().padStart(2, "0");
  const ms = date.getMilliseconds().toString().padStart(3, "0");
  return `${h}:${m}:${s}.${ms}`;
}

function bytesToHex(data: number[]): string {
  return data.map((b) => b.toString(16).toUpperCase().padStart(2, "0")).join(" ");
}

function bytesToAscii(data: number[]): string {
  return data
    .map((b) => (b >= 0x20 && b <= 0x7e ? String.fromCharCode(b) : "."))
    .join("");
}

function getRouterStateName(state: RouterStatus["state"]): string {
  if (typeof state === "string") return state;
  if (typeof state === "object" && state !== null) return state.state;
  return "Unknown";
}

export default function RouterView({ visible, showHex, showDecoder }: RouterViewProps) {
  const { t } = useTranslation();
  const [traffic, setTraffic] = useState<TrafficEntry[]>([]);
  const [status, setStatus] = useState<RouterStatus | null>(null);
  // Auto-scroll had no setter, so the traffic log could not be pinned while
  // reading a busy bus — the line you were looking at scrolled off exactly when
  // it mattered (gh #279).
  const [autoScroll, setAutoScroll] = useState(true);
  const [search, setSearch] = useState("");
  const [directionFilter, setDirectionFilter] = useState<string>("all");
  const [dismissedAlerts, setDismissedAlerts] = useState<Set<string>>(new Set());
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const logRef = useRef<HTMLDivElement>(null);
  const pollRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const lastIndexRef = useRef<number>(0);

  const isIdle = status
    ? getRouterStateName(status.state) === "Idle"
    : true;

  // One request at a time — a tick that fires mid-request would fetch the same
  // traffic again. See the same guard in HexView (gh #305).
  const pollInFlightRef = useRef(false);
  const pollTraffic = useCallback(async () => {
    if (pollInFlightRef.current) return;
    pollInFlightRef.current = true;
    try {
      const [newTraffic, newStatus] = await Promise.all([
        invoke<TrafficEntry[]>("router_traffic", {
          since: lastIndexRef.current,
        }),
        invoke<RouterStatus>("router_status"),
      ]);
      setStatus(newStatus);
      if (newTraffic.length > 0) {
        setTraffic((prev) => {
          const combined = [...prev, ...newTraffic];
          // Keep last 10000 entries in the UI
          return combined.length > 10000
            ? combined.slice(combined.length - 10000)
            : combined;
        });
        lastIndexRef.current =
          newTraffic[newTraffic.length - 1].index + 1;
      }
    } catch {
      // Ignore poll errors
    } finally {
      pollInFlightRef.current = false;
    }
  }, []);

  // Start polling when visible and router is running
  useEffect(() => {
    if (!visible) return;

    // Initial fetch
    pollTraffic();

    pollRef.current = setInterval(pollTraffic, 250);
    return () => {
      if (pollRef.current) clearInterval(pollRef.current);
    };
  }, [visible, pollTraffic]);

  // Track the scroll viewport height so we can window the traffic table.
  useEffect(() => {
    const el = logRef.current;
    if (!el) return;
    const update = () => setViewportH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [visible]);

  // Auto-scroll.
  //
  // `autoScrolledToRef` distinguishes *our* scrolling from the user's: setting
  // scrollTop below fires the same scroll event a drag does, and without that
  // the pane would unpin itself on every appended row.
  //
  // A remembered *position* rather than a one-shot "ignore the next event"
  // flag, because the event is not guaranteed: a browser may coalesce two
  // scrolls, or fire none at all when the value is unchanged, and a flag left
  // set would then swallow the user's next real scroll. Matching the position
  // is idempotent — and a user who lands on exactly that offset is at the
  // bottom anyway, which is the state it would have inferred regardless.
  const autoScrolledToRef = useRef<number | null>(null);
  useEffect(() => {
    if (autoScroll && logRef.current) {
      logRef.current.scrollTop = logRef.current.scrollHeight;
      autoScrolledToRef.current = logRef.current.scrollTop;
    }
  }, [traffic, autoScroll]);

  /**
   * Scrolling up pauses the follow; scrolling back to the bottom resumes it.
   *
   * A toggle alone is not enough on a busy bus: by the time you have found the
   * button, the line you were reading is gone. Reaching for the scrollbar is
   * the gesture that means "stop moving", so it is the one that stops it.
   */
  const handleLogScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    setScrollTop(el.scrollTop);
    if (el.scrollTop === autoScrolledToRef.current) return; // our own scroll
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= AUTOSCROLL_BOTTOM_SLACK;
    setAutoScroll(atBottom);
  }, []);

  // Filter traffic
  const filteredTraffic = traffic.filter((entry) => {
    if (directionFilter !== "all" && entry.direction !== directionFilter) {
      return false;
    }
    if (search) {
      const hex = bytesToHex(entry.data).toLowerCase();
      const ascii = bytesToAscii(entry.data).toLowerCase();
      const q = search.toLowerCase();
      if (!hex.includes(q) && !ascii.includes(q) && !entry.direction.toLowerCase().includes(q)) {
        return false;
      }
    }
    return true;
  });

  if (!visible) return null;

  const stateName = status ? getRouterStateName(status.state) : "Idle";

  // Windowing: only mount the traffic rows visible in the viewport (plus
  // overscan); spacer rows stand in for the rest so the scrollbar geometry is
  // unchanged. When the viewport height is unknown (0 — before layout, or
  // under jsdom in tests) fixedWindow falls back to rendering every row.
  const slice = fixedWindow(
    filteredTraffic.length,
    TRAFFIC_ROW_HEIGHT,
    scrollTop,
    viewportH,
    OVERSCAN
  );
  const visibleTraffic = filteredTraffic.slice(slice.start, slice.end);
  const spacerStyle = (height: number) => ({ height, padding: 0, border: "none" });

  const trafficLog = (
    <div
      className="router-log"
      ref={logRef}
      data-testid="router-traffic-log"
      onScroll={handleLogScroll}
    >
      {filteredTraffic.length === 0 ? (
        <div className="router-log-empty">
          {isIdle ? t("routerView.emptyIdle") : t("routerView.emptyNoTraffic")}
        </div>
      ) : (
        <table className="router-traffic-table">
          <thead><tr><th className="col-time">{t("routerView.colTime")}</th><th className="col-dir">{t("routerView.colDir")}</th><th className="col-hex">{t("routerView.colHex")}</th><th className="col-ascii">{t("routerView.colAscii")}</th></tr></thead>
          <tbody>
            {slice.padTop > 0 && (
              <tr aria-hidden="true"><td colSpan={4} style={spacerStyle(slice.padTop)} /></tr>
            )}
            {visibleTraffic.map((entry) => (
              <tr key={entry.index} className="traffic-row">
                <td className="col-time traffic-time">{formatTimestamp(entry.timestamp)}</td>
                <td className={`col-dir traffic-dir ${entry.direction.includes("A") ? "dir-a-to-b" : "dir-b-to-a"}`}>{entry.direction}</td>
                <td className="col-hex traffic-hex">{bytesToHex(entry.data)}</td>
                <td className="col-ascii traffic-ascii">{bytesToAscii(entry.data)}</td>
              </tr>
            ))}
            {slice.padBottom > 0 && (
              <tr aria-hidden="true"><td colSpan={4} style={spacerStyle(slice.padBottom)} /></tr>
            )}
          </tbody>
        </table>
      )}
    </div>
  );

  return (
    <div className="router-view" data-testid="router-view">
      {/* Status info row (not a toolbar — action buttons are in the app toolbar) */}
      <div className="router-info-bar" data-testid="router-toolbar">
        <ArrowsLeftRight size={16} weight="bold" style={{ color: "var(--accent)" }} />
        <span className="router-label">{t("routerView.router")}</span>
        <span
          className={`router-state router-state-${stateName.toLowerCase()}`}
          data-testid="router-state"
        >
          {stateName}
        </span>
      </div>

      {/* Alert banners */}
      {status && status.config_a && status.config_b && (() => {
        const alerts: { key: string; msg: string; severity: "info" | "warning" }[] = [];
        if (status.config_a.flow_control === "none" && status.config_b.flow_control === "none") {
          alerts.push({ key: "no-fc", msg: t("routerView.alertNoFlowControl"), severity: "info" });
        }
        if (status.config_a.baud_rate !== status.config_b.baud_rate) {
          const ratio = Math.max(status.config_a.baud_rate, status.config_b.baud_rate) / Math.min(status.config_a.baud_rate, status.config_b.baud_rate);
          alerts.push({ key: "baud-mismatch", msg: t("routerView.alertBaudMismatch", { baudA: status.config_a.baud_rate, baudB: status.config_b.baud_rate, ratio: ratio.toFixed(0) }), severity: "warning" });
        }
        if (status.config_a.data_bits !== status.config_b.data_bits || status.config_a.parity !== status.config_b.parity || status.config_a.stop_bits !== status.config_b.stop_bits) {
          alerts.push({ key: "config-mismatch", msg: t("routerView.alertConfigMismatch"), severity: "warning" });
        }
        return alerts
          .filter(a => !dismissedAlerts.has(a.key))
          .map(a => (
            <AlertBanner key={a.key} message={a.msg} severity={a.severity} onDismiss={() => setDismissedAlerts(prev => new Set([...prev, a.key]))} />
          ));
      })()}

      {/* Search + filter */}
      <div className="router-filter-bar">
        <div className="router-search">
          <MagnifyingGlass size={12} />
          <input
            type="text"
            placeholder={t("routerView.searchPlaceholder")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            className="router-search-input"
            data-testid="router-search"
          />
        </div>
        <SegmentedControl
          options={[
            { value: "all", label: t("routerView.filterBoth") },
            { value: "A\u2192B", label: t("routerView.filterAtoB") },
            { value: "B\u2192A", label: t("routerView.filterBtoA") },
          ]}
          value={directionFilter}
          onChange={setDirectionFilter}
        />
        {/* Same control as the hex pane's, so the two logs are operated the
            same way (gh #279). */}
        <button
          className={`hex-view-btn ${autoScroll ? "active" : ""}`}
          onClick={() => setAutoScroll((v) => !v)}
          aria-pressed={autoScroll}
          title={autoScroll ? t("routerView.autoScrollOn") : t("routerView.autoScrollOff")}
          aria-label={autoScroll ? t("routerView.autoScrollOn") : t("routerView.autoScrollOff")}
          data-testid="router-autoscroll-toggle"
        >
          <ArrowDown size={12} />
        </button>
      </div>

      {/* Traffic log + optional hex/decoder side panes. One splitter, collapsed
          when no pane is open, so the log's DOM node never moves: a remount
          loses its scroll position while `scrollTop` keeps the old one, and the
          virtual list then renders rows that are off screen (gh #304). */}
      <div className="router-content-area">
        <ResizableSplitter
          direction="horizontal"
          minFirstPane={200}
          minSecondPane={200}
          defaultFirstPaneSize={500}
          label={t("app.routerTrafficSplitter")}
          collapsed={!showHex && !showDecoder}
        >
          {trafficLog}
          <div className="router-side-panes">
            {showHex && showDecoder ? (
              <ResizableSplitter
                direction="horizontal"
                minFirstPane={150}
                minSecondPane={150}
                label={t("app.hexAndDecoderSplitter")}
              >
                <HexView visible={true} routerMode />
                <DecoderPane routerMode />
              </ResizableSplitter>
            ) : showHex ? (
              <HexView visible={true} routerMode />
            ) : (
              <DecoderPane routerMode />
            )}
          </div>
        </ResizableSplitter>
      </div>

      {/* 3-row status bar */}
      {status && <RouterStatusBar status={status} />}
    </div>
  );
}
