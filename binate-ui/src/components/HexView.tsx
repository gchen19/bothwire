import { useState, useEffect, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowDown, Trash } from "@phosphor-icons/react";

interface HexEntryJson {
  direction: string;
  offset: number;
  hex: string;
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
}

/** Per-byte color classification matching Swift LogPalette.byteColor() */
function byteColor(hexPair: string): string {
  const val = parseInt(hexPair, 16);
  if (isNaN(val)) return "#f0f0f0";
  if (val >= 0x20 && val <= 0x7e) return "#55D4FF"; // printable → cyan
  if (val < 0x20 || val === 0x7f) return "#FF5555"; // control → red
  return "#FFFF55"; // high bytes → yellow
}

export default function HexView({ visible, routerMode }: HexViewProps) {
  const [entries, setEntries] = useState<HexEntryJson[]>([]);
  const [autoScroll, setAutoScroll] = useState(true);
  const scrollRef = useRef<HTMLDivElement>(null);
  const fetchIndexRef = useRef(0);

  // Poll for new hex data
  useEffect(() => {
    if (!visible) return;

    const poll = async () => {
      try {
        const cmd = routerMode ? "router_hex_dump" : "hex_dump";
        const resp = await invoke<HexDumpResponse>(cmd, {
          sinceIndex: fetchIndexRef.current,
        });
        if (resp.entries.length > 0) {
          setEntries((prev) => [...prev, ...resp.entries]);
          fetchIndexRef.current = resp.total_entries;
        }
      } catch {
        // Not connected or command not available — ignore
      }
    };

    // Initial fetch
    poll();
    const interval = setInterval(poll, 200);
    return () => clearInterval(interval);
  }, [visible, routerMode]);

  // Auto-scroll to bottom
  useEffect(() => {
    if (autoScroll && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [entries, autoScroll]);

  const handleClear = useCallback(async () => {
    try {
      await invoke("hex_clear");
      setEntries([]);
      fetchIndexRef.current = 0;
    } catch {
      // ignore
    }
  }, []);

  if (!visible) return null;

  return (
    <div className="hex-view" data-testid="hex-view">
      <div className="hex-view-toolbar">
        <span className="hex-view-title">
          <span className="hex-rx-dot" title="RX">● RX</span>
          {" "}
          <span className="hex-tx-dot" title="TX">● TX</span>
        </span>
        <span className="hex-view-hint">Cmd+F to search</span>
        <div className="hex-view-actions">
          <button
            className={`hex-view-btn ${autoScroll ? "active" : ""}`}
            onClick={() => setAutoScroll(!autoScroll)}
            title={autoScroll ? "Auto-scroll ON" : "Auto-scroll OFF"}
            data-testid="hex-autoscroll-toggle"
          >
            <ArrowDown size={12} />
          </button>
          <button
            className="hex-view-btn"
            onClick={handleClear}
            title="Clear hex view"
            data-testid="hex-clear-btn"
          >
            <Trash size={12} />
          </button>
        </div>
      </div>
      <div className="hex-view-content" ref={scrollRef} data-testid="hex-view-content">
        {entries.length === 0 ? (
          <div className="hex-view-empty">No data yet</div>
        ) : (
          entries.map((entry, idx) => {
            const hexPairs = entry.hex.split(" ").filter(Boolean);
            // Pad ASCII to 16 chars
            const asciiPadded = entry.ascii.padEnd(16);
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
                    <span key={i} style={{ color: byteColor(pair) }}>{pair} </span>
                  ))}
                  {padCount > 0 && <span style={{ visibility: "hidden" }}>{"   ".repeat(padCount)}</span>}
                </span>
                <span className="hex-ascii" data-testid="hex-ascii">
                  <span className="hex-ascii-separator">|</span>{asciiPadded}
                </span>
              </div>
            );
          })
        )}
      </div>
      <div className="hex-view-footer">
        <span>{entries.length} bytes total</span>
        <span className="hex-rx-dot">RX: {entries.filter(e => e.direction === "RX").reduce((a, e) => a + e.hex.split(" ").filter(Boolean).length, 0)}</span>
        <span className="hex-tx-dot">TX: {entries.filter(e => e.direction === "TX").reduce((a, e) => a + e.hex.split(" ").filter(Boolean).length, 0)}</span>
      </div>
    </div>
  );
}
