import { useEffect, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { usePortLink } from "../hooks/usePortLink";

interface ModemStatus {
  cts: boolean;
  dsr: boolean;
  dcd: boolean;
  ri: boolean;
}

interface StatusBarProps {
  /** The session shown: whose modem lines to read, and which to reconnect. */
  sessionId?: string | null;
  connected: boolean;
  portName: string;
  baudRate: number;
  txBytes: number;
  rxBytes: number;
  /** Cumulative bytes shed from the terminal display under back-pressure. */
  displayDroppedBytes?: number;
  sessionType?: string;
  /** An outside client (script / CLI / agent) is driving this session (gh #182). */
  driven?: boolean;
  /** Non-zero while auto-reconnect is retrying — shows "Reconnecting… (#n)"
   *  in place of the plain Disconnected state (gh #183). */
  reconnectAttempt?: number;
}

/** Clock time, in the same form as the backend's line in the terminal. */
const clock = (ms: number) => new Date(ms).toLocaleTimeString("en-GB");

function StatusBar({ sessionId, connected, portName, baudRate, txBytes, rxBytes, displayDroppedBytes = 0, sessionType, driven = false, reconnectAttempt = 0 }: StatusBarProps) {
  const { t } = useTranslation();
  const link = usePortLink(sessionId);
  const [modem, setModem] = useState<ModemStatus>({
    cts: false,
    dsr: false,
    dcd: false,
    ri: false,
  });

  const isSerial = !sessionType || sessionType === "serial";

  const pollModem = useCallback(async () => {
    if (!connected || !isSerial) {
      setModem({ cts: false, dsr: false, dcd: false, ri: false });
      return;
    }
    try {
      const status = await invoke<ModemStatus>("modem_status", { sessionId });
      setModem(status);
    } catch {
      // Ignore errors when not connected
    }
  }, [connected, isSerial, sessionId]);

  useEffect(() => {
    if (!connected || !isSerial) return;
    pollModem();
    const interval = setInterval(pollModem, 1000);
    return () => clearInterval(interval);
  }, [connected, isSerial, pollModem]);

  // Read only while connected: the last poll's values outlive the port, and lit
  // lights are the first thing people look at to see if a device is alive.
  const lit = (signal: keyof ModemStatus) => (connected && modem[signal] ? "active" : "");

  const attempt = connected ? 0 : Math.max(reconnectAttempt, link.attempt);
  const state = connected ? "connected" : attempt > 0 ? "reconnecting" : "disconnected";

  const formatBytes = (n: number): string => {
    if (n < 1024) return `${n}`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)}K`;
    return `${(n / (1024 * 1024)).toFixed(1)}M`;
  };

  // Keep showing which port the session belongs to even after it drops — that
  // is exactly when the user needs to know *which* device went away (gh #179).
  // Styled as stale rather than hidden.
  const portDisplay = () => {
    const cls = `status-port${connected ? "" : " stale"}`;
    if (sessionType === "shell") {
      return <span className={cls}>{t("statusBar.localShell")}</span>;
    }
    if (sessionType === "ssh") {
      return <span className={cls}>{portName}</span>;
    }
    if (!portName) return null;
    return (
      <span className={cls}>
        {portName} @ {baudRate}
      </span>
    );
  };

  return (
    <div className={`status-bar ${state}`} data-testid="status-bar">
      <div className="status-bar-left">
        <span
          className={`status-indicator ${state}`}
          data-testid="connection-indicator"
          data-connected={connected ? "true" : "false"}
          data-reconnect-attempt={attempt || undefined}
        >
          {connected
            ? t("statusBar.connected")
            : attempt > 0
            ? t("statusBar.reconnecting", { n: attempt })
            : t("statusBar.disconnected")}
        </span>
        {portDisplay()}
        {link.lostAt !== null && (
          <span
            className="status-link-times"
            data-testid="status-link-times"
            title={[link.lostAt, link.returnedAt]
              .filter((ms) => ms !== null)
              .map((ms) => new Date(ms).toLocaleString())
              .join(" – ")}
          >
            {link.returnedAt === null
              ? t("statusBar.lostAt", { lost: clock(link.lostAt) })
              : t("statusBar.lostAndReturned", {
                  lost: clock(link.lostAt),
                  returned: clock(link.returnedAt),
                })}
          </span>
        )}
        {isSerial && sessionId && !connected && (
          <button
            className="status-reconnect"
            onClick={link.reconnect}
            disabled={link.reconnecting}
            data-testid="reconnect-btn"
          >
            {t("statusBar.reconnect")}
          </button>
        )}
        {!connected && link.error && (
          <span className="status-error" role="alert" title={link.error}>
            {link.error}
          </span>
        )}
      </div>

      <div className="status-bar-center">
        <span className="status-counters" data-testid="tx-counter">
          TX: {formatBytes(txBytes)}
        </span>
        <span className="status-counters" data-testid="rx-counter">
          RX: {formatBytes(rxBytes)}
        </span>
        {displayDroppedBytes > 0 && (
          <span
            className="status-throttled"
            data-testid="display-throttled"
            title={t("statusBar.displayThrottledTooltip")}
          >
            ⚠ {t("statusBar.displayThrottled", { bytes: formatBytes(displayDroppedBytes) })}
          </span>
        )}
      </div>

      <div className="status-bar-right">
        {driven && (
          <span
            className="status-driven"
            data-testid="status-driven"
            title={t("statusBar.drivenTooltip")}
          >
            ⚡ {t("statusBar.driven")}
          </span>
        )}
        {isSerial && (
          <span className="modem-signals">
            <span className={`modem-led ${lit("cts")}`} title={t("statusBar.cts")}>
              {t("statusBar.cts")}
            </span>
            <span className={`modem-led ${lit("dsr")}`} title={t("statusBar.dsr")}>
              {t("statusBar.dsr")}
            </span>
            <span className={`modem-led ${lit("dcd")}`} title={t("statusBar.dcd")}>
              {t("statusBar.dcd")}
            </span>
          </span>
        )}
      </div>
    </div>
  );
}

export default StatusBar;
