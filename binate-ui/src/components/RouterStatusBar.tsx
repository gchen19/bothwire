import { Circle } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";

interface ModemStatus {
  cts: boolean;
  dsr: boolean;
  dcd: boolean;
  ri: boolean;
}

interface SerialConfig {
  baud_rate: number;
  data_bits: number;
  stop_bits: number;
  parity: string;
  flow_control: string;
}

interface RouterStatusData {
  state: { state: string; message?: string } | string;
  bytes_a_to_b: number;
  bytes_b_to_a: number;
  port_a: string;
  port_b: string;
  entry_count: number;
  config_a?: SerialConfig | null;
  config_b?: SerialConfig | null;
  modem_a?: ModemStatus | null;
  modem_b?: ModemStatus | null;
  bytes_sent_a: number;
  bytes_received_a: number;
  bytes_sent_b: number;
  bytes_received_b: number;
  connected_a: boolean;
  connected_b: boolean;
}

interface RouterStatusBarProps {
  status: RouterStatusData;
}

function formatBytes(n: number): string {
  if (n < 1024) return String(n);
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + "K";
  return (n / (1024 * 1024)).toFixed(1) + "M";
}

function formatBaud(baud: number): string {
  return baud.toLocaleString();
}

function serialParams(cfg: SerialConfig): string {
  const p = cfg.parity === "none" ? "N" : cfg.parity === "odd" ? "O" : "E";
  return `${cfg.data_bits}${p}${cfg.stop_bits}`;
}

function getStateLabel(state: RouterStatusData["state"]): string {
  if (typeof state === "string") return state;
  return state.state;
}

function getStateColor(label: string): string {
  switch (label) {
    case "Running": return "var(--accent)";
    case "Paused": return "var(--syntax-function)";
    case "Stopped": return "var(--fg-faint)";
    case "Idle": return "var(--fg-faint)";
    default: return label.startsWith("Error") ? "var(--err-orange)" : "var(--fg-faint)";
  }
}

function ModemLED({ label, active }: { label: string; active: boolean }) {
  return (
    <span className="router-modem-signal" data-testid={`modem-${label.toLowerCase()}`}>
      <span
        className={`router-modem-dot ${active ? "active" : ""}`}
        style={{ background: active ? "var(--accent)" : "var(--border-strong)" }}
      />
      {label}
    </span>
  );
}

function PortStatusRow({
  label,
  portName,
  config,
  modem,
  connected,
  bytesSent,
  bytesReceived,
}: {
  label: string;
  portName: string;
  config?: SerialConfig | null;
  modem?: ModemStatus | null;
  connected: boolean;
  bytesSent: number;
  bytesReceived: number;
}) {
  const { t } = useTranslation();
  const shortName = portName.split("/").pop() || portName || "—";
  return (
    <div className="router-port-status-row" data-testid={`port-status-${label.toLowerCase()}`}>
      <span
        className="router-port-dot"
        style={{ background: connected ? "var(--accent)" : "var(--err-orange)" }}
      />
      <span className="router-port-label">{label}:</span>
      <span className="router-port-name">{shortName}</span>
      {config && (
        <>
          <span className="router-port-baud">{formatBaud(config.baud_rate)}</span>
          <span className="router-port-params">{serialParams(config)}</span>
        </>
      )}
      <span className="router-port-counter">TX:{formatBytes(bytesSent)}</span>
      <span className="router-port-counter">RX:{formatBytes(bytesReceived)}</span>
      {modem && (
        <span className="router-modem-signals">
          <ModemLED label={t("routerStatusBar.cts")} active={modem.cts} />
          <ModemLED label={t("routerStatusBar.dsr")} active={modem.dsr} />
        </span>
      )}
    </div>
  );
}

export default function RouterStatusBar({ status }: RouterStatusBarProps) {
  const { t } = useTranslation();
  const stateLabel = getStateLabel(status.state);
  const stateColor = getStateColor(stateLabel);

  return (
    <div className="router-status-bar" data-testid="router-status-bar">
      <PortStatusRow
        label="A"
        portName={status.port_a}
        config={status.config_a}
        modem={status.modem_a}
        connected={status.connected_a}
        bytesSent={status.bytes_sent_a}
        bytesReceived={status.bytes_received_a}
      />
      <PortStatusRow
        label="B"
        portName={status.port_b}
        config={status.config_b}
        modem={status.modem_b}
        connected={status.connected_b}
        bytesSent={status.bytes_sent_b}
        bytesReceived={status.bytes_received_b}
      />
      <div className="router-route-status-row" data-testid="route-status-row">
        <span className="router-route-state" style={{ color: stateColor }}>
          {stateLabel === "Running" ? "↔" : stateLabel === "Paused" ? "⏸" : "●"} {stateLabel}
        </span>
        <span className="router-route-counter" style={{ color: "var(--info-blue)" }}>
          A→B: {formatBytes(status.bytes_a_to_b)}
        </span>
        <span className="router-route-counter" style={{ color: "var(--syntax-comment)" }}>
          B→A: {formatBytes(status.bytes_b_to_a)}
        </span>
        <span className="router-route-entries">
          {t("routerStatusBar.entries", { count: status.entry_count })}
        </span>
      </div>
    </div>
  );
}

export type { RouterStatusData };
