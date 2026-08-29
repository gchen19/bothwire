import { useEffect, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

interface ModemStatus {
  cts: boolean;
  dsr: boolean;
  dcd: boolean;
  ri: boolean;
}

interface StatusBarProps {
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

function StatusBar({ connected, portName, baudRate, txBytes, rxBytes, displayDroppedBytes = 0, sessionType, driven = false, reconnectAttempt = 0 }: StatusBarProps) {
  const { t } = useTranslation();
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
      const status = await invoke<ModemStatus>("modem_status");
      setModem(status);
    } catch {
      // Ignore errors when not connected
    }
  }, [connected, isSerial]);

  useEffect(() => {
    if (!connected || !isSerial) return;
    pollModem();
    const interval = setInterval(pollModem, 1000);
    return () => clearInterval(interval);
  }, [connected, isSerial, pollModem]);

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
    <div className="status-bar" data-testid="status-bar">
      <div className="status-bar-left">
        <span
          className={`status-indicator ${
            connected ? "connected" : reconnectAttempt > 0 ? "reconnecting" : "disconnected"
          }`}
          data-testid="connection-indicator"
          data-connected={connected ? "true" : "false"}
          data-reconnect-attempt={reconnectAttempt || undefined}
        >
          {connected
            ? t("statusBar.connected")
            : reconnectAttempt > 0
            ? t("statusBar.reconnecting", { n: reconnectAttempt })
            : t("statusBar.disconnected")}
        </span>
        {portDisplay()}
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
            <span className={`modem-led ${modem.cts ? "active" : ""}`} title={t("statusBar.cts")}>
              {t("statusBar.cts")}
            </span>
            <span className={`modem-led ${modem.dsr ? "active" : ""}`} title={t("statusBar.dsr")}>
              {t("statusBar.dsr")}
            </span>
            <span className={`modem-led ${modem.dcd ? "active" : ""}`} title={t("statusBar.dcd")}>
              {t("statusBar.dcd")}
            </span>
          </span>
        )}
      </div>
    </div>
  );
}

export default StatusBar;
