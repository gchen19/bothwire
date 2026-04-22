import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  PlugsConnected,
  Plugs,
  Play,
  Stop,
  Trash,
  Plus,
  FloppyDisk,
} from "@phosphor-icons/react";

// ===========================================================================
// Types — mirror the Rust IPC shapes in src-tauri/src/modbus/
// ===========================================================================

export type ModbusTransportType = "serialRtu" | "serialAscii" | "tcp";

export type RegisterDataType =
  | "uint16"
  | "int16"
  | "hex"
  | "binary"
  | "float32"
  | "int32"
  | "uint32";

export type WordOrder = "bigEndian" | "littleEndian";

export interface SerialConfig {
  baud_rate: number;
  data_bits: number;
  stop_bits: number;
  parity: string;
  flow_control: string;
}

export interface ModbusClientConfig {
  transportType: ModbusTransportType;
  serialPort: string;
  serialConfig: SerialConfig;
  tcpHost: string;
  tcpPort: number;
  unitId: number;
  timeoutMs: number;
  retries: number;
}

interface ModbusSessionInfo {
  id: string;
  name: string;
  config: ModbusClientConfig;
  connected: boolean;
  polling: boolean;
}

interface RegisterValue {
  address: number;
  raw_value: number;
  timestamp: number;
}

interface DecodedField {
  name: string;
  value: string;
}

interface FrameLogEntry {
  timestamp: number;
  direction: "tx" | "rx";
  raw_bytes: number[];
  summary: string;
  fields: DecodedField[];
  color: "cyan" | "green" | "yellow" | "gray";
}

interface PortInfo {
  path: string;
  description?: string;
}

interface PollTarget {
  unitId: number;
  functionCode: number;
  startAddress: number;
  quantity: number;
  dataType?: RegisterDataType;
  wordOrder?: WordOrder;
  label?: string;
}

// ===========================================================================
// Constants
// ===========================================================================

const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400];

const READ_FCS = [
  { fc: 0x01, label: "FC01 — Read Coils", kind: "coil" as const },
  { fc: 0x02, label: "FC02 — Read Discrete Inputs", kind: "coil" as const },
  { fc: 0x03, label: "FC03 — Read Holding Registers", kind: "register" as const },
  { fc: 0x04, label: "FC04 — Read Input Registers", kind: "register" as const },
];

const DATA_TYPES: { value: RegisterDataType; label: string; regCount: number }[] = [
  { value: "uint16", label: "UInt16", regCount: 1 },
  { value: "int16", label: "Int16", regCount: 1 },
  { value: "hex", label: "Hex", regCount: 1 },
  { value: "binary", label: "Binary", regCount: 1 },
  { value: "uint32", label: "UInt32", regCount: 2 },
  { value: "int32", label: "Int32", regCount: 2 },
  { value: "float32", label: "Float32", regCount: 2 },
];

const DEFAULT_CONFIG: ModbusClientConfig = {
  transportType: "serialRtu",
  serialPort: "",
  serialConfig: {
    baud_rate: 115200,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
  },
  tcpHost: "",
  tcpPort: 502,
  unitId: 1,
  timeoutMs: 1000,
  retries: 0,
};

// ===========================================================================
// Formatters
// ===========================================================================

function formatRegisterValue(
  value: number,
  type: RegisterDataType,
): string {
  switch (type) {
    case "uint16":
      return `${value}`;
    case "int16":
      return `${value > 0x7fff ? value - 0x10000 : value}`;
    case "hex":
      return `0x${value.toString(16).toUpperCase().padStart(4, "0")}`;
    case "binary":
      return `0b${value.toString(2).padStart(16, "0")}`;
    default:
      return `0x${value.toString(16).toUpperCase().padStart(4, "0")}`;
  }
}

function format32Bit(
  high: number,
  low: number,
  type: RegisterDataType,
  wordOrder: WordOrder,
): string {
  const combined =
    wordOrder === "bigEndian"
      ? ((high << 16) >>> 0) | low
      : ((low << 16) >>> 0) | high;
  switch (type) {
    case "uint32":
      return `${combined >>> 0}`;
    case "int32":
      return `${(combined | 0)}`;
    case "float32": {
      const buf = new ArrayBuffer(4);
      new DataView(buf).setUint32(0, combined >>> 0, false);
      const f = new DataView(buf).getFloat32(0, false);
      if (!Number.isFinite(f)) {
        return `0x${(combined >>> 0).toString(16).padStart(8, "0")} (NaN/Inf)`;
      }
      return `${f}`;
    }
    default:
      return `0x${(combined >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
  }
}

function formatTimestamp(ts: number): string {
  const d = new Date(ts);
  const h = d.getHours().toString().padStart(2, "0");
  const m = d.getMinutes().toString().padStart(2, "0");
  const s = d.getSeconds().toString().padStart(2, "0");
  const ms = d.getMilliseconds().toString().padStart(3, "0");
  return `${h}:${m}:${s}.${ms}`;
}

function bytesToHex(bytes: number[]): string {
  return bytes
    .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
    .join(" ");
}

// ===========================================================================
// Component
// ===========================================================================

interface ModbusClientPanelProps {
  visible: boolean;
}

export default function ModbusClientPanel({ visible }: ModbusClientPanelProps) {
  // Session state
  const [sessions, setSessions] = useState<ModbusSessionInfo[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [connectError, setConnectError] = useState<string | null>(null);

  // Connection form
  const [config, setConfig] = useState<ModbusClientConfig>(DEFAULT_CONFIG);
  const [ports, setPorts] = useState<PortInfo[]>([]);
  const [connecting, setConnecting] = useState(false);

  // Request form
  const [fc, setFc] = useState<number>(0x03);
  const [reqUnitId, setReqUnitId] = useState<number>(1);
  const [startAddress, setStartAddress] = useState<number>(0);
  const [quantity, setQuantity] = useState<number>(10);
  const [dataType, setDataType] = useState<RegisterDataType>("uint16");
  const [wordOrder, setWordOrder] = useState<WordOrder>("bigEndian");
  const [writeValue, setWriteValue] = useState<string>("0");
  const [addressBase, setAddressBase] = useState<"zero" | "traditional">("zero");
  const [requestError, setRequestError] = useState<string | null>(null);

  // Results
  const [registers, setRegisters] = useState<RegisterValue[]>([]);
  const [coils, setCoils] = useState<boolean[]>([]);
  const [coilBase, setCoilBase] = useState<number>(0);

  // Polling
  const [polling, setPolling] = useState(false);
  const [pollInterval, setPollInterval] = useState<number>(500);
  const [pollError, setPollError] = useState<string | null>(null);

  // Frame log
  const [frameLog, setFrameLog] = useState<FrameLogEntry[]>([]);
  const frameLogRef = useRef<HTMLDivElement>(null);

  const active = sessions.find((s) => s.id === activeId) ?? null;

  // -------------------------------------------------------------------------
  // Session management
  // -------------------------------------------------------------------------

  const refreshSessions = useCallback(async () => {
    try {
      const list = await invoke<ModbusSessionInfo[]>("modbus_sessions_list");
      setSessions(list);
      // Keep active selection valid, or auto-pick the first session
      setActiveId((prev) => {
        if (prev && list.some((s) => s.id === prev)) return prev;
        return list[0]?.id ?? null;
      });
    } catch (e) {
      console.error("modbus_sessions_list failed:", e);
    }
  }, []);

  const refreshPorts = useCallback(async () => {
    try {
      const p = await invoke<PortInfo[]>("list_ports");
      setPorts(p);
    } catch (e) {
      console.error("list_ports failed:", e);
    }
  }, []);

  const refreshFrameLog = useCallback(async (id: string) => {
    try {
      const log = await invoke<FrameLogEntry[]>("modbus_frame_log", {
        sessionId: id,
      });
      setFrameLog(log);
    } catch (e) {
      console.error("modbus_frame_log failed:", e);
    }
  }, []);

  // Initial load when panel becomes visible
  useEffect(() => {
    if (!visible) return;
    refreshSessions();
    refreshPorts();
  }, [visible, refreshSessions, refreshPorts]);

  // Subscribe to live register data events
  useEffect(() => {
    let unlisten: UnlistenFn | null = null;
    let unlistenErr: UnlistenFn | null = null;
    (async () => {
      unlisten = await listen<{
        sessionId: string;
        registers: RegisterValue[];
        coils: boolean[];
      }>("modbus-data-changed", (event) => {
        if (!event.payload) return;
        if (event.payload.sessionId !== activeId) return;
        if (event.payload.registers.length > 0) {
          setRegisters(event.payload.registers);
        }
        if (event.payload.coils.length > 0) {
          setCoils(event.payload.coils);
        }
      });
      unlistenErr = await listen<{ sessionId: string; error: string }>(
        "modbus-poll-error",
        (event) => {
          if (event.payload?.sessionId === activeId) {
            setPollError(event.payload.error);
          }
        },
      );
    })();
    return () => {
      if (unlisten) unlisten();
      if (unlistenErr) unlistenErr();
    };
  }, [activeId]);

  // Refresh frame log on a modest interval when a session is active
  useEffect(() => {
    if (!visible || !activeId) return;
    refreshFrameLog(activeId);
    const id = setInterval(() => refreshFrameLog(activeId), 750);
    return () => clearInterval(id);
  }, [visible, activeId, refreshFrameLog]);

  // Auto-scroll frame log
  useEffect(() => {
    if (frameLogRef.current) {
      frameLogRef.current.scrollTop = frameLogRef.current.scrollHeight;
    }
  }, [frameLog]);

  // -------------------------------------------------------------------------
  // Connection
  // -------------------------------------------------------------------------

  const handleConnect = async () => {
    setConnectError(null);
    setConnecting(true);
    try {
      const id = await invoke<string>("modbus_connect", {
        config,
        name: null,
      });
      await refreshSessions();
      setActiveId(id);
      setReqUnitId(config.unitId);
    } catch (e) {
      setConnectError(String(e));
    } finally {
      setConnecting(false);
    }
  };

  const handleDisconnect = async (id: string) => {
    try {
      await invoke("modbus_disconnect", { sessionId: id });
      await refreshSessions();
      if (activeId === id) {
        setActiveId(null);
        setRegisters([]);
        setCoils([]);
        setFrameLog([]);
      }
    } catch (e) {
      console.error("modbus_disconnect failed:", e);
    }
  };

  // -------------------------------------------------------------------------
  // Single-shot requests
  // -------------------------------------------------------------------------

  const handleRead = async () => {
    if (!activeId) return;
    setRequestError(null);
    const kind = READ_FCS.find((f) => f.fc === fc)?.kind;
    try {
      if (kind === "register") {
        const cmd =
          fc === 0x03
            ? "modbus_read_holding_registers"
            : "modbus_read_input_registers";
        const regs = await invoke<RegisterValue[]>(cmd, {
          sessionId: activeId,
          unitId: reqUnitId,
          startAddress,
          quantity,
        });
        setRegisters(regs);
        setCoils([]);
      } else if (kind === "coil") {
        const cmd =
          fc === 0x01 ? "modbus_read_coils" : "modbus_read_discrete_inputs";
        const bits = await invoke<boolean[]>(cmd, {
          sessionId: activeId,
          unitId: reqUnitId,
          startAddress,
          quantity,
        });
        setCoils(bits);
        setCoilBase(startAddress);
        setRegisters([]);
      }
    } catch (e) {
      setRequestError(String(e));
    }
  };

  const handleWriteSingleRegister = async () => {
    if (!activeId) return;
    setRequestError(null);
    try {
      const value = parseInt(writeValue, writeValue.startsWith("0x") ? 16 : 10);
      if (Number.isNaN(value)) throw new Error("Invalid value");
      await invoke("modbus_write_single_register", {
        sessionId: activeId,
        unitId: reqUnitId,
        address: startAddress,
        value: value & 0xffff,
      });
    } catch (e) {
      setRequestError(String(e));
    }
  };

  const handleWriteSingleCoil = async (value: boolean) => {
    if (!activeId) return;
    setRequestError(null);
    try {
      await invoke("modbus_write_single_coil", {
        sessionId: activeId,
        unitId: reqUnitId,
        address: startAddress,
        value,
      });
    } catch (e) {
      setRequestError(String(e));
    }
  };

  // -------------------------------------------------------------------------
  // Polling
  // -------------------------------------------------------------------------

  const handleTogglePolling = async () => {
    if (!activeId) return;
    setPollError(null);
    if (polling) {
      try {
        await invoke("modbus_poll_stop", { sessionId: activeId });
        setPolling(false);
        refreshSessions();
      } catch (e) {
        setPollError(String(e));
      }
      return;
    }

    const target: PollTarget = {
      unitId: reqUnitId,
      functionCode: fc,
      startAddress,
      quantity,
      dataType,
      wordOrder,
    };
    try {
      const started = await invoke<boolean>("modbus_poll_start", {
        sessionId: activeId,
        targets: [target],
        intervalMs: pollInterval,
      });
      setPolling(started);
      refreshSessions();
    } catch (e) {
      setPollError(String(e));
    }
  };

  const handleClearFrameLog = async () => {
    if (!activeId) return;
    await invoke("modbus_clear_frame_log", { sessionId: activeId });
    setFrameLog([]);
  };

  // -------------------------------------------------------------------------
  // Render
  // -------------------------------------------------------------------------

  if (!visible) return null;

  const selectedFc = READ_FCS.find((f) => f.fc === fc);
  const showRegisters = selectedFc?.kind === "register";
  const showCoils = selectedFc?.kind === "coil";
  const displayAddress = (addr: number) => {
    if (addressBase === "zero") return `${addr}`;
    const base =
      fc === 0x03
        ? 40001
        : fc === 0x04
          ? 30001
          : fc === 0x01
            ? 1
            : fc === 0x02
              ? 10001
              : addr;
    return `${base + addr}`;
  };

  return (
    <div className="modbus-panel" data-testid="modbus-panel">
      {/* Session bar */}
      <div className="modbus-session-bar">
        <span className="modbus-label">Modbus Client</span>
        {sessions.length > 0 && (
          <select
            className="modbus-session-select"
            value={activeId ?? ""}
            onChange={(e) => setActiveId(e.target.value)}
          >
            {sessions.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name} {s.connected ? "●" : "○"} {s.polling ? "(polling)" : ""}
              </option>
            ))}
          </select>
        )}
        {active && (
          <button
            className="icon-button"
            title="Disconnect this session"
            onClick={() => handleDisconnect(active.id)}
          >
            <Plugs size={16} />
          </button>
        )}
      </div>

      {/* Connection form */}
      {!active && (
        <div className="modbus-section">
          <div className="modbus-section-title">New Connection</div>
          <div className="modbus-form">
            <label>
              Transport
              <select
                value={config.transportType}
                onChange={(e) =>
                  setConfig({
                    ...config,
                    transportType: e.target.value as ModbusTransportType,
                  })
                }
              >
                <option value="serialRtu">Serial RTU</option>
                <option value="tcp">Modbus TCP</option>
                <option value="serialAscii" disabled>
                  Serial ASCII (coming soon)
                </option>
              </select>
            </label>

            {config.transportType === "serialRtu" && (
              <>
                <label>
                  Port
                  <select
                    value={config.serialPort}
                    onChange={(e) =>
                      setConfig({ ...config, serialPort: e.target.value })
                    }
                  >
                    <option value="">(select port)</option>
                    {ports.map((p) => (
                      <option key={p.path} value={p.path}>
                        {p.path}
                        {p.description ? ` — ${p.description}` : ""}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Baud
                  <select
                    value={config.serialConfig.baud_rate}
                    onChange={(e) =>
                      setConfig({
                        ...config,
                        serialConfig: {
                          ...config.serialConfig,
                          baud_rate: parseInt(e.target.value, 10),
                        },
                      })
                    }
                  >
                    {BAUD_RATES.map((b) => (
                      <option key={b} value={b}>
                        {b}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Parity
                  <select
                    value={config.serialConfig.parity}
                    onChange={(e) =>
                      setConfig({
                        ...config,
                        serialConfig: {
                          ...config.serialConfig,
                          parity: e.target.value,
                        },
                      })
                    }
                  >
                    <option value="none">None</option>
                    <option value="even">Even</option>
                    <option value="odd">Odd</option>
                  </select>
                </label>
              </>
            )}

            {config.transportType === "tcp" && (
              <>
                <label>
                  Host
                  <input
                    type="text"
                    placeholder="192.168.1.10"
                    value={config.tcpHost}
                    onChange={(e) =>
                      setConfig({ ...config, tcpHost: e.target.value })
                    }
                  />
                </label>
                <label>
                  Port
                  <input
                    type="number"
                    min={1}
                    max={65535}
                    value={config.tcpPort}
                    onChange={(e) =>
                      setConfig({
                        ...config,
                        tcpPort: parseInt(e.target.value, 10) || 502,
                      })
                    }
                  />
                </label>
              </>
            )}

            <label>
              Unit ID
              <input
                type="number"
                min={0}
                max={247}
                value={config.unitId}
                onChange={(e) =>
                  setConfig({ ...config, unitId: parseInt(e.target.value, 10) || 1 })
                }
              />
            </label>
            <label>
              Timeout (ms)
              <input
                type="number"
                min={100}
                max={60000}
                value={config.timeoutMs}
                onChange={(e) =>
                  setConfig({
                    ...config,
                    timeoutMs: parseInt(e.target.value, 10) || 1000,
                  })
                }
              />
            </label>
            <label>
              Retries
              <input
                type="number"
                min={0}
                max={10}
                value={config.retries}
                onChange={(e) =>
                  setConfig({ ...config, retries: parseInt(e.target.value, 10) || 0 })
                }
              />
            </label>

            <button
              className="modbus-connect-btn"
              onClick={handleConnect}
              disabled={
                connecting ||
                (config.transportType === "serialRtu" && !config.serialPort) ||
                (config.transportType === "tcp" && !config.tcpHost)
              }
            >
              <PlugsConnected size={14} /> Connect
            </button>
          </div>
          {connectError && (
            <div className="modbus-error">{connectError}</div>
          )}
        </div>
      )}

      {/* Active session — request + results + log */}
      {active && (
        <>
          <div className="modbus-section">
            <div className="modbus-section-title">Request</div>
            <div className="modbus-form">
              <label>
                Function
                <select
                  value={fc}
                  onChange={(e) => setFc(parseInt(e.target.value, 10))}
                >
                  {READ_FCS.map((f) => (
                    <option key={f.fc} value={f.fc}>
                      {f.label}
                    </option>
                  ))}
                  <option value={0x05}>FC05 — Write Single Coil</option>
                  <option value={0x06}>FC06 — Write Single Register</option>
                </select>
              </label>
              <label>
                Unit ID
                <input
                  type="number"
                  min={0}
                  max={247}
                  value={reqUnitId}
                  onChange={(e) =>
                    setReqUnitId(parseInt(e.target.value, 10) || 1)
                  }
                />
              </label>
              <label>
                Address
                <input
                  type="number"
                  min={0}
                  max={65535}
                  value={startAddress}
                  onChange={(e) =>
                    setStartAddress(parseInt(e.target.value, 10) || 0)
                  }
                />
              </label>
              {selectedFc && (
                <label>
                  Quantity
                  <input
                    type="number"
                    min={1}
                    max={125}
                    value={quantity}
                    onChange={(e) =>
                      setQuantity(parseInt(e.target.value, 10) || 1)
                    }
                  />
                </label>
              )}
              {showRegisters && (
                <>
                  <label>
                    Type
                    <select
                      value={dataType}
                      onChange={(e) =>
                        setDataType(e.target.value as RegisterDataType)
                      }
                    >
                      {DATA_TYPES.map((dt) => (
                        <option key={dt.value} value={dt.value}>
                          {dt.label}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    Word Order
                    <select
                      value={wordOrder}
                      onChange={(e) =>
                        setWordOrder(e.target.value as WordOrder)
                      }
                    >
                      <option value="bigEndian">AB CD (Big Endian)</option>
                      <option value="littleEndian">
                        CD AB (Little Endian)
                      </option>
                    </select>
                  </label>
                </>
              )}
              <label>
                Address Base
                <select
                  value={addressBase}
                  onChange={(e) =>
                    setAddressBase(e.target.value as "zero" | "traditional")
                  }
                >
                  <option value="zero">0-based</option>
                  <option value="traditional">4xxxx / 3xxxx</option>
                </select>
              </label>

              {(fc === 0x03 ||
                fc === 0x04 ||
                fc === 0x01 ||
                fc === 0x02) && (
                <button className="modbus-read-btn" onClick={handleRead}>
                  Read
                </button>
              )}
              {fc === 0x06 && (
                <>
                  <label>
                    Value
                    <input
                      type="text"
                      value={writeValue}
                      onChange={(e) => setWriteValue(e.target.value)}
                      placeholder="e.g. 42 or 0x002A"
                    />
                  </label>
                  <button
                    className="modbus-read-btn"
                    onClick={handleWriteSingleRegister}
                  >
                    Write
                  </button>
                </>
              )}
              {fc === 0x05 && (
                <>
                  <button
                    className="modbus-read-btn"
                    onClick={() => handleWriteSingleCoil(true)}
                  >
                    Set ON
                  </button>
                  <button
                    className="modbus-read-btn"
                    onClick={() => handleWriteSingleCoil(false)}
                  >
                    Set OFF
                  </button>
                </>
              )}

              {(fc === 0x03 ||
                fc === 0x04 ||
                fc === 0x01 ||
                fc === 0x02) && (
                <>
                  <label>
                    Poll (ms)
                    <input
                      type="number"
                      min={50}
                      max={60000}
                      value={pollInterval}
                      onChange={(e) =>
                        setPollInterval(parseInt(e.target.value, 10) || 500)
                      }
                    />
                  </label>
                  <button
                    className="modbus-read-btn"
                    onClick={handleTogglePolling}
                  >
                    {polling ? (
                      <>
                        <Stop size={14} /> Stop
                      </>
                    ) : (
                      <>
                        <Play size={14} /> Start Poll
                      </>
                    )}
                  </button>
                </>
              )}
            </div>
            {requestError && (
              <div className="modbus-error">{requestError}</div>
            )}
            {pollError && <div className="modbus-error">{pollError}</div>}
          </div>

          {/* Register table */}
          {showRegisters && registers.length > 0 && (
            <div className="modbus-section">
              <div className="modbus-section-title">
                Registers ({registers.length})
              </div>
              <div className="modbus-table-wrap">
                <table className="modbus-table">
                  <thead>
                    <tr>
                      <th>Address</th>
                      <th>Raw</th>
                      <th>Value</th>
                    </tr>
                  </thead>
                  <tbody>
                    {registers.map((r, i) => {
                      const typeInfo = DATA_TYPES.find(
                        (t) => t.value === dataType,
                      );
                      const spans2 = typeInfo?.regCount === 2;
                      if (spans2 && i % 2 !== 0) return null;
                      const high = r.raw_value;
                      const low = registers[i + 1]?.raw_value ?? 0;
                      const formatted = spans2
                        ? format32Bit(high, low, dataType, wordOrder)
                        : formatRegisterValue(r.raw_value, dataType);
                      const addrLabel = displayAddress(r.address);
                      return (
                        <tr key={`${r.address}-${i}`}>
                          <td>{addrLabel}</td>
                          <td className="mono">
                            0x{r.raw_value.toString(16).toUpperCase().padStart(4, "0")}
                            {spans2 &&
                              ` 0x${low.toString(16).toUpperCase().padStart(4, "0")}`}
                          </td>
                          <td>{formatted}</td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {/* Coil list */}
          {showCoils && coils.length > 0 && (
            <div className="modbus-section">
              <div className="modbus-section-title">Coils ({coils.length})</div>
              <div className="modbus-table-wrap">
                <table className="modbus-table">
                  <thead>
                    <tr>
                      <th>Address</th>
                      <th>State</th>
                    </tr>
                  </thead>
                  <tbody>
                    {coils.map((c, i) => (
                      <tr key={i}>
                        <td>{displayAddress(coilBase + i)}</td>
                        <td>
                          <span
                            className={
                              c ? "coil-on" : "coil-off"
                            }
                          >
                            {c ? "ON" : "OFF"}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {/* Raw frame log */}
          <div className="modbus-section modbus-frame-log-section">
            <div className="modbus-section-title">
              <span>Raw Frame Log</span>
              <button
                className="icon-button"
                title="Clear log"
                onClick={handleClearFrameLog}
              >
                <Trash size={14} />
              </button>
            </div>
            <div className="modbus-frame-log" ref={frameLogRef}>
              {frameLog.length === 0 ? (
                <div className="modbus-empty">No frames yet.</div>
              ) : (
                frameLog.map((f, i) => (
                  <div
                    key={`${f.timestamp}-${i}`}
                    className={`modbus-frame modbus-frame-${f.color}`}
                  >
                    <span className="modbus-frame-ts">
                      {formatTimestamp(f.timestamp)}
                    </span>
                    <span className="modbus-frame-dir">
                      {f.direction === "tx" ? "→" : "←"}
                    </span>
                    <span className="modbus-frame-summary">{f.summary}</span>
                    <span className="modbus-frame-bytes mono">
                      {bytesToHex(f.raw_bytes)}
                    </span>
                  </div>
                ))
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
