import { useState, useEffect, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Play,
  Stop,
  Pause,
  Eraser,
  Warning,
  ArrowsLeftRight,
  MagnifyingGlass,
  ArrowDown,
  HashStraight,
  Waveform,
} from "@phosphor-icons/react";
import HexView from "./HexView";
import DecoderPane from "./DecoderPane";
import ResizableSplitter from "./ResizableSplitter";
import RouterStatusBar from "./RouterStatusBar";
import type { RouterStatusData } from "./RouterStatusBar";
import AlertBanner from "./AlertBanner";
import SegmentedControl from "./SegmentedControl";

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
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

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

export default function RouterView({ visible }: RouterViewProps) {
  const [traffic, setTraffic] = useState<TrafficEntry[]>([]);
  const [status, setStatus] = useState<RouterStatus | null>(null);
  const [autoScroll, setAutoScroll] = useState(true);
  const [search, setSearch] = useState("");
  const [directionFilter, setDirectionFilter] = useState<string>("all");
  const [dismissedAlerts, setDismissedAlerts] = useState<Set<string>>(new Set());
  const [showHex, setShowHex] = useState(false);
  const [showDecoder, setShowDecoder] = useState(false);
  const logRef = useRef<HTMLDivElement>(null);
  const pollRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const lastIndexRef = useRef<number>(0);

  const isRunning = status
    ? getRouterStateName(status.state) === "Running"
    : false;
  const isPaused = status
    ? getRouterStateName(status.state) === "Paused"
    : false;
  const isStopped = status
    ? getRouterStateName(status.state) === "Stopped"
    : false;
  const isIdle = status
    ? getRouterStateName(status.state) === "Idle"
    : true;

  const pollTraffic = useCallback(async () => {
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

  // Auto-scroll
  useEffect(() => {
    if (autoScroll && logRef.current) {
      logRef.current.scrollTop = logRef.current.scrollHeight;
    }
  }, [traffic, autoScroll]);

  const handleStop = async () => {
    try {
      await invoke("router_stop");
      await pollTraffic();
    } catch (e) {
      console.error("Router stop failed:", e);
    }
  };

  const handlePause = async () => {
    try {
      await invoke("router_pause");
      await pollTraffic();
    } catch (e) {
      console.error("Router pause failed:", e);
    }
  };

  const handleResume = async () => {
    try {
      await invoke("router_resume");
      await pollTraffic();
    } catch (e) {
      console.error("Router resume failed:", e);
    }
  };

  const handleClear = async () => {
    try {
      await invoke("router_clear");
      setTraffic([]);
      lastIndexRef.current = 0;
    } catch (e) {
      console.error("Router clear failed:", e);
    }
  };

  const handleEmergencyStop = async () => {
    try {
      await invoke("router_emergency_stop");
      await pollTraffic();
    } catch (e) {
      console.error("Router emergency stop failed:", e);
    }
  };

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

  return (
    <div className="router-view" data-testid="router-view">
      {/* Toolbar */}
      <div className="router-toolbar" data-testid="router-toolbar">
        <div className="router-toolbar-left">
          <ArrowsLeftRight size={16} weight="bold" style={{ color: "#4ec9b0" }} />
          <span className="router-label">Router</span>
          <span
            className={`router-state router-state-${stateName.toLowerCase()}`}
            data-testid="router-state"
          >
            {stateName}
          </span>
        </div>

        <div className="router-toolbar-actions">
          <button
            className={`toolbar-btn ${showHex ? "active" : ""}`}
            onClick={() => setShowHex(!showHex)}
            title="Toggle Hex View"
            data-testid="router-hex-toggle"
          >
            <HashStraight size={14} />
          </button>
          <button
            className={`toolbar-btn ${showDecoder ? "active" : ""}`}
            onClick={() => setShowDecoder(!showDecoder)}
            title="Toggle Decoder"
            data-testid="router-decoder-toggle"
          >
            <Waveform size={14} />
          </button>
          {(isRunning || isPaused) && (
            <>
              {isRunning ? (
                <button
                  className="toolbar-btn"
                  onClick={handlePause}
                  title="Pause forwarding"
                  data-testid="router-pause-btn"
                >
                  <Pause size={14} />
                </button>
              ) : (
                <button
                  className="toolbar-btn"
                  onClick={handleResume}
                  title="Resume forwarding"
                  data-testid="router-resume-btn"
                >
                  <Play size={14} />
                </button>
              )}
              <button
                className="toolbar-btn"
                onClick={handleStop}
                title="Stop router"
                data-testid="router-stop-btn"
              >
                <Stop size={14} />
              </button>
              <button
                className="toolbar-btn router-emergency-btn"
                onClick={handleEmergencyStop}
                title="Emergency Stop"
                data-testid="router-emergency-btn"
              >
                <Warning size={14} weight="fill" />
              </button>
            </>
          )}

          <button
            className="toolbar-btn"
            onClick={handleClear}
            title="Clear traffic log"
            data-testid="router-clear-btn"
          >
            <Eraser size={14} />
          </button>

          <button
            className={`toolbar-btn ${autoScroll ? "active" : ""}`}
            onClick={() => setAutoScroll(!autoScroll)}
            title="Toggle auto-scroll"
            data-testid="router-autoscroll-btn"
          >
            <ArrowDown size={14} />
          </button>
        </div>
      </div>

      {/* Alert banners */}
      {status && status.config_a && status.config_b && (() => {
        const alerts: { key: string; msg: string; severity: "info" | "warning" }[] = [];
        if (status.config_a.flow_control === "none" && status.config_b.flow_control === "none") {
          alerts.push({ key: "no-fc", msg: "No flow control on either port. Data may be lost at high throughput.", severity: "info" });
        }
        if (status.config_a.baud_rate !== status.config_b.baud_rate) {
          const ratio = Math.max(status.config_a.baud_rate, status.config_b.baud_rate) / Math.min(status.config_a.baud_rate, status.config_b.baud_rate);
          alerts.push({ key: "baud-mismatch", msg: `Baud rate mismatch: A=${status.config_a.baud_rate}, B=${status.config_b.baud_rate} (${ratio.toFixed(0)}×). Data loss likely.`, severity: "warning" });
        }
        if (status.config_a.data_bits !== status.config_b.data_bits || status.config_a.parity !== status.config_b.parity || status.config_a.stop_bits !== status.config_b.stop_bits) {
          alerts.push({ key: "config-mismatch", msg: "Serial parameters differ between ports. Data corruption likely.", severity: "warning" });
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
            placeholder="Search hex/ASCII..."
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            className="router-search-input"
            data-testid="router-search"
          />
        </div>
        <SegmentedControl
          options={[
            { value: "all", label: "Both" },
            { value: "A\u2192B", label: "A\u2192B" },
            { value: "B\u2192A", label: "B\u2192A" },
          ]}
          value={directionFilter}
          onChange={setDirectionFilter}
        />
      </div>

      {/* Traffic log + optional side panes */}
      <div className="router-content-row" style={{ display: 'flex', flex: 1, minHeight: 0 }}>
        {(showHex || showDecoder) ? (
          <ResizableSplitter direction="horizontal" minFirstPane={200} minSecondPane={200}>
            <div className="router-log" ref={logRef} data-testid="router-traffic-log">
              {filteredTraffic.length === 0 ? (
                <div className="router-log-empty">
                  {isIdle ? "Start the router to see traffic" : "No traffic yet"}
                </div>
              ) : (
                <table className="router-traffic-table">
                  <thead>
                    <tr>
                      <th className="col-time">Time</th>
                      <th className="col-dir">Dir</th>
                      <th className="col-hex">Hex</th>
                      <th className="col-ascii">ASCII</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filteredTraffic.map((entry) => (
                      <tr key={entry.index} className="traffic-row">
                        <td className="col-time traffic-time">{formatTimestamp(entry.timestamp)}</td>
                        <td className={`col-dir traffic-dir ${entry.direction.includes("A") ? "dir-a-to-b" : "dir-b-to-a"}`}>{entry.direction}</td>
                        <td className="col-hex traffic-hex">{bytesToHex(entry.data)}</td>
                        <td className="col-ascii traffic-ascii">{bytesToAscii(entry.data)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
            <div className="router-side-panes" style={{ display: 'flex', flexDirection: 'row', flex: 1 }}>
              {showHex && showDecoder ? (
                <ResizableSplitter direction="horizontal" minFirstPane={150} minSecondPane={150}>
                  <HexView visible={true} />
                  <DecoderPane />
                </ResizableSplitter>
              ) : (
                <>
                  {showHex && <HexView visible={true} />}
                  {showDecoder && <DecoderPane />}
                </>
              )}
            </div>
          </ResizableSplitter>
        ) : (
          <div className="router-log" ref={logRef} data-testid="router-traffic-log" style={{ flex: 1 }}>
            {filteredTraffic.length === 0 ? (
              <div className="router-log-empty">
                {isIdle ? "Start the router to see traffic" : "No traffic yet"}
              </div>
            ) : (
              <table className="router-traffic-table">
                <thead>
                  <tr>
                    <th className="col-time">Time</th>
                    <th className="col-dir">Dir</th>
                    <th className="col-hex">Hex</th>
                    <th className="col-ascii">ASCII</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredTraffic.map((entry) => (
                    <tr key={entry.index} className="traffic-row">
                      <td className="col-time traffic-time">{formatTimestamp(entry.timestamp)}</td>
                      <td className={`col-dir traffic-dir ${entry.direction.includes("A") ? "dir-a-to-b" : "dir-b-to-a"}`}>{entry.direction}</td>
                      <td className="col-hex traffic-hex">{bytesToHex(entry.data)}</td>
                      <td className="col-ascii traffic-ascii">{bytesToAscii(entry.data)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        )}
      </div>

      {/* 3-row status bar */}
      {status && <RouterStatusBar status={status} />}
    </div>
  );
}
