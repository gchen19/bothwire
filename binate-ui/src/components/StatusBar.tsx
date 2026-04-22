import { useEffect, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";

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
  sessionType?: string;
}

function StatusBar({ connected, portName, baudRate, txBytes, rxBytes, sessionType }: StatusBarProps) {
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

  const portDisplay = () => {
    if (!connected) return null;
    if (sessionType === "shell") {
      return <span className="status-port">Local Shell</span>;
    }
    if (sessionType === "ssh") {
      return <span className="status-port">{portName}</span>;
    }
    return (
      <span className="status-port">
        {portName} @ {baudRate}
      </span>
    );
  };

  return (
    <div className="status-bar">
      <div className="status-bar-left">
        <span className={`status-indicator ${connected ? "connected" : ""}`}>
          {connected ? "Connected" : "Disconnected"}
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
      </div>

      <div className="status-bar-right">
        {isSerial && (
          <span className="modem-signals">
            <span className={`modem-led ${modem.cts ? "active" : ""}`} title="CTS">
              CTS
            </span>
            <span className={`modem-led ${modem.dsr ? "active" : ""}`} title="DSR">
              DSR
            </span>
            <span className={`modem-led ${modem.dcd ? "active" : ""}`} title="DCD">
              DCD
            </span>
          </span>
        )}
      </div>
    </div>
  );
}

export default StatusBar;
