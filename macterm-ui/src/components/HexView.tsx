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
}

export default function HexView({ visible }: HexViewProps) {
  const [entries, setEntries] = useState<HexEntryJson[]>([]);
  const [autoScroll, setAutoScroll] = useState(true);
  const scrollRef = useRef<HTMLDivElement>(null);
  const fetchIndexRef = useRef(0);

  // Poll for new hex data
  useEffect(() => {
    if (!visible) return;

    const poll = async () => {
      try {
        const resp = await invoke<HexDumpResponse>("hex_dump", {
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
  }, [visible]);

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
        <span className="hex-view-title">Hex View</span>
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
          entries.map((entry, idx) => (
            <div className="hex-row" key={idx}>
              <span
                className={`hex-dir ${
                  entry.direction === "TX" ? "hex-dir-tx" : "hex-dir-rx"
                }`}
                data-testid="hex-direction"
              >
                {entry.direction}
              </span>
              <span className="hex-bytes" data-testid="hex-bytes">
                {entry.hex}
              </span>
              <span className="hex-ascii" data-testid="hex-ascii">
                {entry.ascii}
              </span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
