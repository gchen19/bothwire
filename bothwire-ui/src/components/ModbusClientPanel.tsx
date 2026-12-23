import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  PlugsConnected,
  Plugs,
  Play,
  Stop,
  Trash,
  ArrowsClockwise,
  ListBullets,
  FloppyDisk,
  DownloadSimple,
} from "@phosphor-icons/react";

// ===========================================================================
// Types — mirror the Rust IPC shapes in src-tauri/src/modbus/
// ===========================================================================

export type ModbusTransportType =
  | "serialRtu"
  | "serialAscii"
  | "tcp"
  | "tcpTunnel";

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

/** A user-supplied annotation for a register (typed view + label). Mirrors
 *  `RegisterAnnotation` in src-tauri/src/modbus/config.rs. */
interface RegisterAnnotation {
  address: number;
  label: string;
  dataType: RegisterDataType;
  wordOrder: WordOrder;
}

/**
 * A persisted Modbus device profile. Mirrors `ModbusDeviceProfile` in
 * src-tauri/src/modbus/config.rs, whose `config: ModbusClientConfig` is
 * `#[serde(flatten)]`-ed — so the connection fields live at the *top level*
 * of the JSON, not under a nested `config` key.
 */
interface ModbusDeviceProfile {
  id: string;
  name: string;
  // Flattened ModbusClientConfig fields:
  transportType: ModbusTransportType;
  serialPort: string;
  serialConfig: SerialConfig;
  tcpHost: string;
  tcpPort: number;
  unitId: number;
  timeoutMs: number;
  retries: number;
  // Profile-only fields:
  pollIntervalMs: number;
  registers: RegisterAnnotation[];
  lastUsed: string | null;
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

// Server / simulator -------------------------------------------------------

type ModbusRegisterKind = "holding" | "input" | "coil" | "discrete";

interface ModbusServerConfig {
  bindHost: string;
  bindPort: number;
}

interface ModbusServerInfo {
  id: string;
  name: string;
  bindAddress: string;
  connectionCount: number;
  requestCount: number;
  running: boolean;
}

type PanelMode = "client" | "server";

const REGISTER_KINDS: { value: ModbusRegisterKind; writable: boolean }[] = [
  { value: "holding", writable: true },
  { value: "input", writable: true },
  { value: "coil", writable: true },
  { value: "discrete", writable: true },
];

const DEFAULT_SERVER_CONFIG: ModbusServerConfig = {
  bindHost: "127.0.0.1",
  bindPort: 502,
};

// ===========================================================================
// Constants
// ===========================================================================

const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400];

const READ_FCS = [
  { fc: 0x01, kind: "coil" as const },
  { fc: 0x02, kind: "coil" as const },
  { fc: 0x03, kind: "register" as const },
  { fc: 0x04, kind: "register" as const },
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

/** Extract the runtime connection config out of a saved profile (the profile's
 *  connection fields are flattened at the top level, see `ModbusDeviceProfile`). */
function configFromProfile(p: ModbusDeviceProfile): ModbusClientConfig {
  return {
    transportType: p.transportType,
    serialPort: p.serialPort,
    serialConfig: p.serialConfig,
    tcpHost: p.tcpHost,
    tcpPort: p.tcpPort,
    unitId: p.unitId,
    timeoutMs: p.timeoutMs,
    retries: p.retries,
  };
}

/** One-line summary of a profile's transport for the list row. */
function profileSummary(p: ModbusDeviceProfile): string {
  if (p.transportType === "tcp" || p.transportType === "tcpTunnel") {
    const label = p.transportType === "tcpTunnel" ? "Tunnel" : "TCP";
    return `${label} ${p.tcpHost || "?"}:${p.tcpPort} · #${p.unitId}`;
  }
  return `${p.serialPort || "—"} @ ${p.serialConfig.baud_rate} · #${p.unitId}`;
}

// ===========================================================================
// Component
// ===========================================================================

interface ModbusClientPanelProps {
  visible: boolean;
  /**
   * Id of the Modbus session selected in the sidebar / tab strip, when the
   * panel is being shown *as* that session rather than as the standalone
   * connect form (gh #191). Null shows the connect form.
   */
  selectedId?: string | null;
  /** Which registry `selectedId` belongs to — a client session or a server. */
  selectedKind?: "client" | "server" | null;
  /**
   * The panel was opened to create a *new* connection (toolbar / New
   * Connection → Modbus) rather than to show a selected session. Suppresses
   * the auto-adopt-first-session behaviour so the connect form is reachable
   * while other Modbus sessions are already open.
   */
  newConnection?: boolean;
  /** Bumped by App after it closes a Modbus session, to force a re-read. */
  refreshSignal?: number;
  /**
   * Called after this panel connects/disconnects a client or starts/stops a
   * server, so App can refresh the session list the sidebar renders.
   */
  onSessionsChanged?: () => void;
}

export default function ModbusClientPanel({
  visible,
  selectedId = null,
  selectedKind = null,
  newConnection = false,
  refreshSignal = 0,
  onSessionsChanged,
}: ModbusClientPanelProps) {
  const { t } = useTranslation();

  // Translated label maps for module-scope constant arrays
  const REGISTER_KIND_LABELS: Record<ModbusRegisterKind, string> = {
    holding: t("modbusClient.registerKindHolding"),
    input: t("modbusClient.registerKindInput"),
    coil: t("modbusClient.registerKindCoil"),
    discrete: t("modbusClient.registerKindDiscrete"),
  };

  const FC_LABELS: Record<number, string> = {
    0x01: t("modbusClient.fc01"),
    0x02: t("modbusClient.fc02"),
    0x03: t("modbusClient.fc03"),
    0x04: t("modbusClient.fc04"),
  };

  // Session state
  const [sessions, setSessions] = useState<ModbusSessionInfo[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [connectError, setConnectError] = useState<string | null>(null);

  // Connection form
  const [config, setConfig] = useState<ModbusClientConfig>(DEFAULT_CONFIG);
  const [ports, setPorts] = useState<PortInfo[]>([]);
  const [connecting, setConnecting] = useState(false);

  // Device profiles (persisted connection configs)
  const [profiles, setProfiles] = useState<ModbusDeviceProfile[]>([]);
  const [showSaveForm, setShowSaveForm] = useState(false);
  const [saveName, setSaveName] = useState("");
  const [profileError, setProfileError] = useState<string | null>(null);
  const [deleteConfirm, setDeleteConfirm] = useState<string | null>(null);

  // Request form
  const [fc, setFc] = useState<number>(0x03);
  const [reqUnitId, setReqUnitId] = useState<number>(1);
  const [startAddress, setStartAddress] = useState<number>(0);
  const [quantity, setQuantity] = useState<number>(10);
  const [dataType, setDataType] = useState<RegisterDataType>("uint16");
  const [wordOrder, setWordOrder] = useState<WordOrder>("bigEndian");
  const [writeValue, setWriteValue] = useState<string>("0");
  // Comma-separated list for multi-coil (FC0F) / multi-register (FC10) writes.
  const [writeValues, setWriteValues] = useState<string>("0, 0");
  // Result of the last Read Exception Status (FC07), or null if not read yet.
  const [exceptionStatus, setExceptionStatus] = useState<number | null>(null);
  const [addressBase, setAddressBase] = useState<"zero" | "traditional">("zero");
  const [requestError, setRequestError] = useState<string | null>(null);
  // True while a single-shot read/write/apply request is in flight, so the
  // request buttons can disable and rapid clicks don't queue concurrent invokes.
  const [busy, setBusy] = useState(false);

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
  // Show the per-frame annotated field breakdown (unit/fc/addr/count/crc …) that
  // the backend already parses into FrameLogEntry.fields. A single toggle for
  // both logs — robust against the rolling frame array (no per-row state).
  const [showFrameFields, setShowFrameFields] = useState(false);

  // Mode: client (default) vs server / simulator
  const [mode, setMode] = useState<PanelMode>("client");

  // Server / simulator state
  const [serverConfig, setServerConfig] =
    useState<ModbusServerConfig>(DEFAULT_SERVER_CONFIG);
  const [server, setServer] = useState<ModbusServerInfo | null>(null);
  const [serverError, setServerError] = useState<string | null>(null);
  const [serverStarting, setServerStarting] = useState(false);

  // Data-table editor
  const [tableKind, setTableKind] = useState<ModbusRegisterKind>("holding");
  const [tableStart, setTableStart] = useState<number>(0);
  const [tableCount, setTableCount] = useState<number>(10);
  const [tableValues, setTableValues] = useState<number[]>([]);
  const [tableDirty, setTableDirty] = useState(false);
  const [tableError, setTableError] = useState<string | null>(null);

  // Server frame log
  const [serverFrameLog, setServerFrameLog] = useState<FrameLogEntry[]>([]);
  const serverFrameLogRef = useRef<HTMLDivElement>(null);

  const active = sessions.find((s) => s.id === activeId) ?? null;

  // -------------------------------------------------------------------------
  // Session management
  // -------------------------------------------------------------------------

  // Latest sidebar selection, read inside async refreshes so a re-list never
  // yanks the panel off the session the user has selected (gh #191).
  const selectedIdRef = useRef<string | null>(selectedId);
  useEffect(() => {
    selectedIdRef.current = selectedId;
  }, [selectedId]);

  const newConnectionRef = useRef(newConnection);
  useEffect(() => {
    newConnectionRef.current = newConnection;
    // Opened to make a new connection — drop any adopted session so the
    // connect form is what the user sees.
    if (newConnection) setActiveId(null);
  }, [newConnection]);

  const refreshSessions = useCallback(async () => {
    try {
      const list = await invoke<ModbusSessionInfo[]>("modbus_sessions_list");
      setSessions(list);
      // Prefer the sidebar-selected session, then keep the current selection
      // valid, else auto-pick the first one.
      setActiveId((prev) => {
        const wanted = selectedIdRef.current;
        if (wanted && list.some((s) => s.id === wanted)) return wanted;
        if (newConnectionRef.current) return prev;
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

  const refreshProfiles = useCallback(async () => {
    try {
      const list = await invoke<ModbusDeviceProfile[]>("modbus_profiles_list");
      // Guard against a non-array (e.g. a stubbed/empty backend) so the list
      // render never dereferences `.length` on null.
      setProfiles(Array.isArray(list) ? list : []);
    } catch (e) {
      console.error("modbus_profiles_list failed:", e);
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
    refreshProfiles();
  }, [visible, refreshSessions, refreshPorts, refreshProfiles]);

  // Follow the session selected in the sidebar / tab strip (gh #191). A Modbus
  // connection is a first-class session now, so selecting its entry is what
  // scopes this panel — the mode toggle below only matters when the panel is
  // shown standalone (no Modbus session selected yet).
  useEffect(() => {
    if (!selectedKind) return;
    setMode(selectedKind === "server" ? "server" : "client");
    if (selectedKind === "client" && selectedId) setActiveId(selectedId);
  }, [selectedId, selectedKind]);

  // App bumps `refreshSignal` after closing a Modbus entry from the sidebar,
  // so the panel's own lists don't keep a session it just disconnected.
  useEffect(() => {
    if (refreshSignal === 0) return;
    refreshSessions();
  }, [refreshSignal, refreshSessions]);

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

  // Keep the local polling flag authoritative with the session's real state.
  // Without this, re-selecting an already-polling session shows "Start Poll",
  // and the backend's "already running" no-op (returns false) would leave the
  // button stuck — the user couldn't stop the poll. Syncing from active.polling
  // also clears the flag when a session is disconnected/removed.
  useEffect(() => {
    setPolling(active?.polling ?? false);
  }, [activeId, active?.polling]);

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
      onSessionsChanged?.();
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
      onSessionsChanged?.();
      if (activeId === id) {
        setActiveId(null);
        setRegisters([]);
        setCoils([]);
        setFrameLog([]);
        setExceptionStatus(null);
        setPolling(false);
        setPollError(null);
      }
    } catch (e) {
      console.error("modbus_disconnect failed:", e);
    }
  };

  // -------------------------------------------------------------------------
  // Device profiles
  // -------------------------------------------------------------------------

  // Connect using an explicit config (used by both the form and profiles so a
  // freshly-loaded profile doesn't race the async `setConfig`).
  const connectWithConfig = useCallback(
    async (cfg: ModbusClientConfig, name: string | null, profileId?: string) => {
      setConnectError(null);
      setConnecting(true);
      try {
        const id = await invoke<string>("modbus_connect", { config: cfg, name });
        if (profileId) {
          // Bump recents ordering; failure here must not block the connection.
          try {
            await invoke("modbus_profile_mark_used", { id: profileId });
            await refreshProfiles();
          } catch (e) {
            console.error("modbus_profile_mark_used failed:", e);
          }
        }
        await refreshSessions();
        setActiveId(id);
        setReqUnitId(cfg.unitId);
        onSessionsChanged?.();
      } catch (e) {
        setConnectError(String(e));
      } finally {
        setConnecting(false);
      }
    },
    [refreshSessions, refreshProfiles, onSessionsChanged],
  );

  // Save the current connection form as a named profile.
  const handleSaveProfile = async () => {
    const name = saveName.trim();
    if (!name) return;
    const profile: ModbusDeviceProfile = {
      id: crypto.randomUUID(),
      name,
      ...config,
      pollIntervalMs: pollInterval,
      registers: [],
      lastUsed: null,
    };
    try {
      await invoke("modbus_profile_save", { profile });
      await refreshProfiles();
      setSaveName("");
      setShowSaveForm(false);
      setProfileError(null);
    } catch (e) {
      setProfileError(String(e));
    }
  };

  // Load a profile into the connection form (does not connect).
  const handleLoadProfile = (p: ModbusDeviceProfile) => {
    setConfig(configFromProfile(p));
    setPollInterval(p.pollIntervalMs);
    setReqUnitId(p.unitId);
    setProfileError(null);
    setConnectError(null);
  };

  // Load + connect a profile, marking it used so recents ordering works.
  const handleConnectProfile = (p: ModbusDeviceProfile) => {
    const cfg = configFromProfile(p);
    setConfig(cfg);
    setPollInterval(p.pollIntervalMs);
    return connectWithConfig(cfg, p.name, p.id);
  };

  const handleDeleteProfile = async (id: string) => {
    try {
      await invoke("modbus_profile_delete", { id });
      await refreshProfiles();
      setDeleteConfirm(null);
      setProfileError(null);
    } catch (e) {
      setProfileError(String(e));
    }
  };

  // -------------------------------------------------------------------------
  // Single-shot requests
  // -------------------------------------------------------------------------

  const handleRead = async () => {
    if (!activeId || busy) return;
    setRequestError(null);
    setBusy(true);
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
    } finally {
      setBusy(false);
    }
  };

  const handleWriteSingleRegister = async () => {
    if (!activeId || busy) return;
    setRequestError(null);
    setBusy(true);
    try {
      const value = parseInt(writeValue, writeValue.startsWith("0x") ? 16 : 10);
      if (Number.isNaN(value)) throw new Error(t("modbusClient.invalidValue"));
      await invoke("modbus_write_single_register", {
        sessionId: activeId,
        unitId: reqUnitId,
        address: startAddress,
        value: value & 0xffff,
      });
    } catch (e) {
      setRequestError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleWriteSingleCoil = async (value: boolean) => {
    if (!activeId || busy) return;
    setRequestError(null);
    setBusy(true);
    try {
      await invoke("modbus_write_single_coil", {
        sessionId: activeId,
        unitId: reqUnitId,
        address: startAddress,
        value,
      });
    } catch (e) {
      setRequestError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // Parse a comma/space-separated list of register values (decimal or 0x hex),
  // masking each to 16 bits. Throws on an empty list or any unparsable entry.
  const parseRegisterList = (raw: string): number[] => {
    const parts = raw
      .split(/[,\s]+/)
      .map((p) => p.trim())
      .filter((p) => p.length > 0);
    if (parts.length === 0) throw new Error(t("modbusClient.invalidValues"));
    return parts.map((p) => {
      const v = parseInt(p, p.startsWith("0x") || p.startsWith("0X") ? 16 : 10);
      if (Number.isNaN(v)) throw new Error(t("modbusClient.invalidValues"));
      return v & 0xffff;
    });
  };

  // Parse a comma/space-separated list of coil bits. Accepts 1/0, on/off,
  // true/false (case-insensitive). Throws on an empty list.
  const parseCoilList = (raw: string): boolean[] => {
    const parts = raw
      .split(/[,\s]+/)
      .map((p) => p.trim())
      .filter((p) => p.length > 0);
    if (parts.length === 0) throw new Error(t("modbusClient.invalidValues"));
    return parts.map((p) => {
      const low = p.toLowerCase();
      return low === "1" || low === "on" || low === "true";
    });
  };

  const handleWriteMultipleRegisters = async () => {
    if (!activeId || busy) return;
    setRequestError(null);
    setBusy(true);
    try {
      const values = parseRegisterList(writeValues);
      await invoke("modbus_write_multiple_registers", {
        sessionId: activeId,
        unitId: reqUnitId,
        startAddress,
        values,
      });
    } catch (e) {
      setRequestError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleWriteMultipleCoils = async () => {
    if (!activeId || busy) return;
    setRequestError(null);
    setBusy(true);
    try {
      const values = parseCoilList(writeValues);
      await invoke("modbus_write_multiple_coils", {
        sessionId: activeId,
        unitId: reqUnitId,
        startAddress,
        values,
      });
    } catch (e) {
      setRequestError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleReadExceptionStatus = async () => {
    if (!activeId || busy) return;
    setRequestError(null);
    setExceptionStatus(null);
    setBusy(true);
    try {
      const status = await invoke<number>("modbus_read_exception_status", {
        sessionId: activeId,
        unitId: reqUnitId,
      });
      setExceptionStatus(status & 0xff);
    } catch (e) {
      setRequestError(String(e));
    } finally {
      setBusy(false);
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

    // Coil polls return a bare boolean[] with no addresses, so capture the base
    // now — otherwise polled coils would be labeled from a stale base address.
    if (fc === 0x01 || fc === 0x02) setCoilBase(startAddress);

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
    try {
      await invoke("modbus_clear_frame_log", { sessionId: activeId });
      setFrameLog([]);
    } catch (e) {
      setRequestError(String(e));
    }
  };

  // -------------------------------------------------------------------------
  // Server / simulator
  // -------------------------------------------------------------------------

  // Pick up any already-running server when entering server mode.
  const refreshServerStatus = useCallback(async () => {
    try {
      const list = await invoke<ModbusServerInfo[]>("modbus_server_status");
      setServer((prev) => {
        // A server selected in the sidebar wins over whatever the panel had.
        const wanted = selectedIdRef.current;
        const selected = wanted ? list.find((s) => s.id === wanted) : undefined;
        if (selected) return selected;
        if (prev) {
          return list.find((s) => s.id === prev.id) ?? null;
        }
        return list[0] ?? null;
      });
    } catch (e) {
      console.error("modbus_server_status failed:", e);
    }
  }, []);

  const readBackTable = useCallback(
    async (serverId: string, kind: ModbusRegisterKind, start: number, count: number) => {
      try {
        const values = await invoke<number[]>("modbus_server_get_registers", {
          serverId,
          kind,
          startAddress: start,
          quantity: count,
        });
        setTableValues(values);
        setTableDirty(false);
        setTableError(null);
      } catch (e) {
        setTableError(String(e));
      }
    },
    [],
  );

  const handleStartServer = async () => {
    setServerError(null);
    setServerStarting(true);
    try {
      const info = await invoke<ModbusServerInfo>("modbus_server_start", {
        config: serverConfig,
        name: null,
      });
      setServer(info);
      await readBackTable(info.id, tableKind, tableStart, tableCount);
      onSessionsChanged?.();
    } catch (e) {
      setServerError(String(e));
    } finally {
      setServerStarting(false);
    }
  };

  const handleStopServer = async () => {
    if (!server) return;
    try {
      await invoke("modbus_server_stop", { serverId: server.id });
    } catch (e) {
      console.error("modbus_server_stop failed:", e);
    }
    setServer(null);
    setTableValues([]);
    setServerFrameLog([]);
    onSessionsChanged?.();
  };

  const handleApplyTable = async () => {
    if (!server || busy) return;
    setTableError(null);
    setBusy(true);
    try {
      await invoke("modbus_server_set_registers", {
        serverId: server.id,
        kind: tableKind,
        startAddress: tableStart,
        values: tableValues.map((v) => v & 0xffff),
      });
      setTableDirty(false);
      await readBackTable(server.id, tableKind, tableStart, tableCount);
    } catch (e) {
      setTableError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleClearServerFrameLog = async () => {
    if (!server) return;
    try {
      await invoke("modbus_server_clear_frame_log", { serverId: server.id });
      setServerFrameLog([]);
    } catch (e) {
      setServerError(String(e));
    }
  };

  const setTableCell = (index: number, raw: string) => {
    const isCoilKind = tableKind === "coil" || tableKind === "discrete";
    let v: number;
    if (isCoilKind) {
      v = raw === "1" || raw.toLowerCase() === "on" || raw.toLowerCase() === "true" ? 1 : 0;
    } else {
      v = parseInt(raw, raw.startsWith("0x") ? 16 : 10);
      if (Number.isNaN(v)) v = 0;
    }
    setTableValues((prev) => {
      const next = [...prev];
      next[index] = v & 0xffff;
      return next;
    });
    setTableDirty(true);
  };

  // Enter/leave server mode: load status.
  useEffect(() => {
    if (!visible || mode !== "server") return;
    refreshServerStatus();
  }, [visible, mode, refreshServerStatus]);

  // Server half of the sidebar-close refresh (gh #191) — see the client-side
  // `refreshSignal` effect above.
  useEffect(() => {
    if (refreshSignal === 0) return;
    refreshServerStatus();
  }, [refreshSignal, refreshServerStatus]);

  // Poll server status + frame log while a server is running.
  useEffect(() => {
    if (!visible || mode !== "server" || !server) return;
    const id = setInterval(async () => {
      refreshServerStatus();
      try {
        const log = await invoke<FrameLogEntry[]>("modbus_server_frame_log", {
          serverId: server.id,
        });
        setServerFrameLog(log);
      } catch (e) {
        console.error("modbus_server_frame_log failed:", e);
      }
    }, 750);
    return () => clearInterval(id);
  }, [visible, mode, server, refreshServerStatus]);

  // Re-read the data table when the selected range changes (if no unsaved edits).
  useEffect(() => {
    if (mode !== "server" || !server || tableDirty) return;
    readBackTable(server.id, tableKind, tableStart, tableCount);
  }, [mode, server, tableKind, tableStart, tableCount, tableDirty, readBackTable]);

  // Auto-scroll server frame log.
  useEffect(() => {
    if (serverFrameLogRef.current) {
      serverFrameLogRef.current.scrollTop =
        serverFrameLogRef.current.scrollHeight;
    }
  }, [serverFrameLog]);

  // -------------------------------------------------------------------------
  // Render
  // -------------------------------------------------------------------------

  if (!visible) return null;

  const selectedFc = READ_FCS.find((f) => f.fc === fc);
  const showRegisters = selectedFc?.kind === "register";
  const showCoils = selectedFc?.kind === "coil";
  // Traditional Modbus address offset for the current function code (0 in
  // 0-based mode): FC01/05 → 0xxxx (1-based), FC02 → 1xxxx, FC04 → 3xxxx,
  // FC03/06 → 4xxxx. BOTH the request address input and the result labels apply
  // this offset so the two stay in one convention — previously the toggle only
  // relabeled output while the input stayed raw 0-based.
  const baseOffset = (fcCode: number): number => {
    if (addressBase === "zero") return 0;
    switch (fcCode) {
      case 0x01:
      case 0x05:
      case 0x0f:
        return 1;
      case 0x02:
        return 10001;
      case 0x04:
        return 30001;
      case 0x03:
      case 0x06:
      case 0x10:
        return 40001;
      default:
        return 0;
    }
  };
  const displayAddress = (addr: number) => `${addr + baseOffset(fc)}`;

  // One frame-log row: the summary line, plus the backend-parsed field
  // breakdown when "field details" is on. Shared by the client and server logs.
  const renderFrameRow = (f: FrameLogEntry, i: number) => (
    <div
      key={`${f.timestamp}-${i}`}
      className={`modbus-frame modbus-frame-${f.color}`}
    >
      <div className="modbus-frame-head">
        <span className="modbus-frame-ts">{formatTimestamp(f.timestamp)}</span>
        <span className="modbus-frame-dir">
          {f.direction === "tx" ? "→" : "←"}
        </span>
        <span className="modbus-frame-summary">{f.summary}</span>
        <span className="modbus-frame-bytes mono">
          {bytesToHex(f.raw_bytes)}
        </span>
      </div>
      {showFrameFields && f.fields && f.fields.length > 0 && (
        <div className="modbus-frame-fields">
          {f.fields.map((fld, j) => (
            <span key={j} className="modbus-frame-field">
              <span className="modbus-frame-field-name">{fld.name}</span>
              <span className="modbus-frame-field-value mono">{fld.value}</span>
            </span>
          ))}
        </div>
      )}
    </div>
  );

  return (
    <div className="modbus-panel" data-testid="modbus-panel">
      {/* Session bar */}
      <div className="modbus-session-bar">
        <div className="modbus-mode-toggle" role="tablist">
          <button
            role="tab"
            aria-selected={mode === "client"}
            className={`modbus-mode-btn${mode === "client" ? " active" : ""}`}
            onClick={() => setMode("client")}
          >
            {t("modbusClient.modeClient")}
          </button>
          <button
            role="tab"
            aria-selected={mode === "server"}
            className={`modbus-mode-btn${mode === "server" ? " active" : ""}`}
            onClick={() => setMode("server")}
          >
            {t("modbusClient.modeServer")}
          </button>
        </div>
        {mode === "client" && sessions.length > 0 && (
          <select
            className="modbus-session-select"
            value={activeId ?? ""}
            onChange={(e) => setActiveId(e.target.value)}
          >
            {sessions.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name} {s.connected ? "●" : "○"} {s.polling ? t("modbusClient.pollingLabel") : ""}
              </option>
            ))}
          </select>
        )}
        {mode === "client" && active && (
          <button
            className="icon-button"
            title={t("modbusClient.disconnectSession")}
            onClick={() => handleDisconnect(active.id)}
          >
            <Plugs size={16} />
          </button>
        )}
      </div>

      {/* Connection form */}
      {mode === "client" && !active && (
        <>
        <div className="modbus-section">
          <div className="modbus-section-title">{t("modbusClient.newConnection")}</div>
          <div className="modbus-form form-grid">
            <label>
              {t("modbusClient.transport")}
              <select
                value={config.transportType}
                onChange={(e) =>
                  setConfig({
                    ...config,
                    transportType: e.target.value as ModbusTransportType,
                  })
                }
              >
                <option value="serialRtu">{t("modbusClient.serialRtu")}</option>
                <option value="serialAscii">{t("modbusClient.serialAscii")}</option>
                <option value="tcp">{t("modbusClient.modbusTcp")}</option>
                <option value="tcpTunnel">{t("modbusClient.tcpTunnel")}</option>
              </select>
            </label>

            {(config.transportType === "serialRtu" ||
              config.transportType === "serialAscii") && (
              <>
                <label>
                  {t("modbusClient.port")}
                  <select
                    data-testid="modbus-serial-port-select"
                    value={config.serialPort}
                    onChange={(e) =>
                      setConfig({ ...config, serialPort: e.target.value })
                    }
                  >
                    <option value="">{t("modbusClient.selectPort")}</option>
                    {ports.map((p) => (
                      <option key={p.path} value={p.path}>
                        {p.path}
                        {p.description ? ` — ${p.description}` : ""}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t("modbusClient.baud")}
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
                  {t("modbusClient.parity")}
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
                    <option value="none">{t("modbusClient.parityNone")}</option>
                    <option value="even">{t("modbusClient.parityEven")}</option>
                    <option value="odd">{t("modbusClient.parityOdd")}</option>
                  </select>
                </label>
              </>
            )}

            {(config.transportType === "tcp" ||
              config.transportType === "tcpTunnel") && (
              <>
                <label>
                  {t("modbusClient.host")}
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
                  {t("modbusClient.port")}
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
              {t("modbusClient.unitId")}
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
              {t("modbusClient.timeoutMs")}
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
              {t("modbusClient.retries")}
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
                ((config.transportType === "serialRtu" ||
                  config.transportType === "serialAscii") &&
                  !config.serialPort) ||
                ((config.transportType === "tcp" ||
                  config.transportType === "tcpTunnel") &&
                  !config.tcpHost)
              }
            >
              <PlugsConnected size={14} /> {t("modbusClient.connect")}
            </button>
          </div>
          {connectError && (
            <div className="modbus-error">{connectError}</div>
          )}
        </div>

        {/* Device profiles — save / load / connect / delete */}
        <div className="modbus-section">
          <div className="modbus-section-title">
            <span>{t("modbusClient.deviceProfiles")}</span>
            <button
              className={`icon-button${showSaveForm ? " active" : ""}`}
              title={t("modbusClient.saveProfileTitle")}
              onClick={() => {
                setShowSaveForm((v) => !v);
                setDeleteConfirm(null);
              }}
              aria-label={t("modbusClient.saveProfileTitle")}
              data-testid="modbus-save-profile-toggle"
            >
              <FloppyDisk size={14} />
            </button>
          </div>

          {showSaveForm && (
            <div className="modbus-form form-grid" data-testid="modbus-save-profile-form">
              <label>
                {t("modbusClient.profileName")}
                <input
                  type="text"
                  value={saveName}
                  placeholder={t("modbusClient.profileNamePlaceholder")}
                  onChange={(e) => setSaveName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") handleSaveProfile();
                  }}
                  data-testid="modbus-profile-name-input"
                  autoFocus
                />
              </label>
              <button
                className="modbus-read-btn"
                onClick={handleSaveProfile}
                disabled={!saveName.trim()}
                data-testid="modbus-save-profile-confirm"
              >
                <FloppyDisk size={14} /> {t("modbusClient.saveProfile")}
              </button>
            </div>
          )}

          {profileError && <div className="modbus-error">{profileError}</div>}

          <div className="modbus-profile-list" data-testid="modbus-profile-list">
            {profiles.length === 0 ? (
              <div className="modbus-empty">{t("modbusClient.noProfiles")}</div>
            ) : (
              profiles.map((p) => (
                <div
                  key={p.id}
                  className="modbus-profile-item"
                  data-testid="modbus-profile-item"
                >
                  <div className="modbus-profile-info">
                    <div className="modbus-profile-name">{p.name}</div>
                    <div className="modbus-profile-summary mono">
                      {profileSummary(p)}
                    </div>
                  </div>
                  <div className="modbus-profile-actions">
                    <button
                      className="icon-button"
                      title={t("modbusClient.loadProfile")}
                      onClick={() => handleLoadProfile(p)}
                      data-testid="modbus-load-profile-btn"
                    >
                      <DownloadSimple size={16} />
                    </button>
                    <button
                      className="icon-button"
                      title={t("modbusClient.connectProfile")}
                      onClick={() => handleConnectProfile(p)}
                      disabled={connecting}
                      data-testid="modbus-connect-profile-btn"
                    >
                      <PlugsConnected size={16} />
                    </button>
                    {deleteConfirm === p.id ? (
                      <div className="modbus-profile-delete-confirm">
                        <span>{t("modbusClient.deleteProfileConfirm")}</span>
                        <button
                          className="modbus-read-btn"
                          onClick={() => handleDeleteProfile(p.id)}
                          data-testid="modbus-confirm-delete-profile-btn"
                        >
                          {t("modbusClient.yes")}
                        </button>
                        <button
                          className="icon-button"
                          onClick={() => setDeleteConfirm(null)}
                          title={t("modbusClient.no")}
                        >
                          {t("modbusClient.no")}
                        </button>
                      </div>
                    ) : (
                      <button
                        className="icon-button"
                        title={t("modbusClient.deleteProfile")}
                        onClick={() => setDeleteConfirm(p.id)}
                        data-testid="modbus-delete-profile-btn"
                      >
                        <Trash size={16} />
                      </button>
                    )}
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
        </>
      )}

      {/* Active session — request + results + log */}
      {mode === "client" && active && (
        <>
          <div className="modbus-section">
            <div className="modbus-section-title">{t("modbusClient.request")}</div>
            <div className="modbus-form form-grid">
              {/* The function name is the longest value in this row by far
                  ("FC03 — Read Holding Registers"); on an even grid it is the
                  one field that truncates, so it takes two columns. */}
              <label className="form-field-span-2">
                {t("modbusClient.function")}
                <select
                  value={fc}
                  onChange={(e) => setFc(parseInt(e.target.value, 10))}
                >
                  {READ_FCS.map((f) => (
                    <option key={f.fc} value={f.fc}>
                      {FC_LABELS[f.fc]}
                    </option>
                  ))}
                  <option value={0x05}>{t("modbusClient.fc05")}</option>
                  <option value={0x06}>{t("modbusClient.fc06")}</option>
                  <option value={0x0f}>{t("modbusClient.fc0f")}</option>
                  <option value={0x10}>{t("modbusClient.fc10")}</option>
                  <option value={0x07}>{t("modbusClient.fc07")}</option>
                </select>
              </label>
              <label>
                {t("modbusClient.unitId")}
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
                {t("modbusClient.address")}
                <input
                  type="number"
                  min={baseOffset(fc)}
                  max={65535 + baseOffset(fc)}
                  value={startAddress + baseOffset(fc)}
                  onChange={(e) =>
                    setStartAddress(
                      Math.max(
                        0,
                        (parseInt(e.target.value, 10) || 0) - baseOffset(fc),
                      ),
                    )
                  }
                />
              </label>
              {selectedFc && (
                <label>
                  {t("modbusClient.quantity")}
                  <input
                    type="number"
                    min={1}
                    max={fc === 0x01 || fc === 0x02 ? 2000 : 125}
                    value={quantity}
                    onChange={(e) => {
                      const max = fc === 0x01 || fc === 0x02 ? 2000 : 125;
                      setQuantity(
                        Math.min(
                          max,
                          Math.max(1, parseInt(e.target.value, 10) || 1),
                        ),
                      );
                    }}
                  />
                </label>
              )}
              {showRegisters && (
                <>
                  <label>
                    {t("modbusClient.type")}
                    <select
                      value={dataType}
                      onChange={(e) =>
                        setDataType(e.target.value as RegisterDataType)
                      }
                    >
                      {DATA_TYPES.map((dt) => (
                        <option key={dt.value} value={dt.value}>
                          {t(`modbusClient.dataType.${dt.value}`, {
                            defaultValue: dt.label,
                          })}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    {t("modbusClient.wordOrder")}
                    <select
                      value={wordOrder}
                      onChange={(e) =>
                        setWordOrder(e.target.value as WordOrder)
                      }
                    >
                      <option value="bigEndian">{t("modbusClient.bigEndian")}</option>
                      <option value="littleEndian">
                        {t("modbusClient.littleEndian")}
                      </option>
                    </select>
                  </label>
                </>
              )}
              <label>
                {t("modbusClient.addressBase")}
                <select
                  value={addressBase}
                  onChange={(e) =>
                    setAddressBase(e.target.value as "zero" | "traditional")
                  }
                >
                  <option value="zero">{t("modbusClient.addressBaseZero")}</option>
                  <option value="traditional">{t("modbusClient.addressBaseTraditional")}</option>
                </select>
              </label>

              {(fc === 0x03 ||
                fc === 0x04 ||
                fc === 0x01 ||
                fc === 0x02) && (
                <button
                  className="modbus-read-btn"
                  onClick={handleRead}
                  disabled={busy}
                >
                  {t("modbusClient.read")}
                </button>
              )}
              {fc === 0x06 && (
                <>
                  <label>
                    {t("modbusClient.value")}
                    <input
                      type="text"
                      value={writeValue}
                      onChange={(e) => setWriteValue(e.target.value)}
                      placeholder={t("modbusClient.valuePlaceholder")}
                    />
                  </label>
                  <button
                    className="modbus-read-btn"
                    onClick={handleWriteSingleRegister}
                    disabled={busy}
                  >
                    {t("modbusClient.write")}
                  </button>
                </>
              )}
              {fc === 0x05 && (
                <>
                  <button
                    className="modbus-read-btn"
                    onClick={() => handleWriteSingleCoil(true)}
                    disabled={busy}
                  >
                    {t("modbusClient.setOn")}
                  </button>
                  <button
                    className="modbus-read-btn"
                    onClick={() => handleWriteSingleCoil(false)}
                    disabled={busy}
                  >
                    {t("modbusClient.setOff")}
                  </button>
                </>
              )}
              {(fc === 0x0f || fc === 0x10) && (
                <>
                  <label>
                    {t("modbusClient.values")}
                    <input
                      type="text"
                      data-testid="modbus-write-values"
                      value={writeValues}
                      onChange={(e) => setWriteValues(e.target.value)}
                      placeholder={
                        fc === 0x0f
                          ? t("modbusClient.coilValuesPlaceholder")
                          : t("modbusClient.registerValuesPlaceholder")
                      }
                    />
                  </label>
                  <button
                    className="modbus-read-btn"
                    onClick={
                      fc === 0x0f
                        ? handleWriteMultipleCoils
                        : handleWriteMultipleRegisters
                    }
                    disabled={busy}
                  >
                    {t("modbusClient.write")}
                  </button>
                </>
              )}
              {fc === 0x07 && (
                <button
                  className="modbus-read-btn"
                  onClick={handleReadExceptionStatus}
                  disabled={busy}
                >
                  {t("modbusClient.readExceptionStatus")}
                </button>
              )}

              {(fc === 0x03 ||
                fc === 0x04 ||
                fc === 0x01 ||
                fc === 0x02) && (
                <>
                  <label>
                    {t("modbusClient.pollMs")}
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
                        <Stop size={14} /> {t("modbusClient.stop")}
                      </>
                    ) : (
                      <>
                        <Play size={14} /> {t("modbusClient.startPoll")}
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

          {/* Exception status result (FC07) */}
          {fc === 0x07 && exceptionStatus !== null && (
            <div className="modbus-section">
              <div className="modbus-section-title">
                {t("modbusClient.exceptionStatus")}
              </div>
              <div className="modbus-server-status">
                <span className="mono" data-testid="modbus-exception-status">
                  0x{exceptionStatus.toString(16).toUpperCase().padStart(2, "0")}
                  {" · "}
                  0b{exceptionStatus.toString(2).padStart(8, "0")}
                </span>
              </div>
            </div>
          )}

          {/* Register table */}
          {showRegisters && registers.length > 0 && (
            <div className="modbus-section">
              <div className="modbus-section-title">
                {t("modbusClient.registersCount", { count: registers.length })}
              </div>
              <div className="modbus-table-wrap">
                <table className="modbus-table">
                  <thead>
                    <tr>
                      <th>{t("modbusClient.address")}</th>
                      <th>{t("modbusClient.raw")}</th>
                      <th>{t("modbusClient.value")}</th>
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
              <div className="modbus-section-title">{t("modbusClient.coilsCount", { count: coils.length })}</div>
              <div className="modbus-table-wrap">
                <table className="modbus-table">
                  <thead>
                    <tr>
                      <th>{t("modbusClient.address")}</th>
                      <th>{t("modbusClient.state")}</th>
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
                            {c ? t("modbusClient.on") : t("modbusClient.off")}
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
              <span>{t("modbusClient.rawFrameLog")}</span>
              <button
                className={`icon-button${showFrameFields ? " active" : ""}`}
                title={t("modbusClient.toggleFieldDetails")}
                onClick={() => setShowFrameFields((v) => !v)}
              >
                <ListBullets size={14} />
              </button>
              <button
                className="icon-button"
                title={t("modbusClient.clearLog")}
                onClick={handleClearFrameLog}
              >
                <Trash size={14} />
              </button>
            </div>
            <div className="modbus-frame-log" ref={frameLogRef}>
              {frameLog.length === 0 ? (
                <div className="modbus-empty">{t("modbusClient.noFramesYet")}</div>
              ) : (
                frameLog.map(renderFrameRow)
              )}
            </div>
          </div>
        </>
      )}

      {/* ============================ Server mode ============================ */}
      {mode === "server" && !server && (
        <div className="modbus-section">
          <div className="modbus-section-title">{t("modbusClient.startSimulator")}</div>
          <div className="modbus-form form-grid">
            <label>
              {t("modbusClient.bindHost")}
              <input
                type="text"
                value={serverConfig.bindHost}
                placeholder="127.0.0.1"
                onChange={(e) =>
                  setServerConfig({ ...serverConfig, bindHost: e.target.value })
                }
              />
            </label>
            <label>
              {t("modbusClient.port")}
              <input
                type="number"
                min={0}
                max={65535}
                value={serverConfig.bindPort}
                onChange={(e) =>
                  setServerConfig({
                    ...serverConfig,
                    bindPort: parseInt(e.target.value, 10) || 0,
                  })
                }
              />
            </label>
            <button
              className="modbus-connect-btn"
              onClick={handleStartServer}
              disabled={serverStarting || !serverConfig.bindHost}
            >
              <Play size={14} /> {t("modbusClient.startServer")}
            </button>
          </div>
          <div className="modbus-hint">
            {t("modbusClient.serverPortHint")}
          </div>
          {serverError && <div className="modbus-error">{serverError}</div>}
        </div>
      )}

      {mode === "server" && server && (
        <>
          {/* Server status */}
          <div className="modbus-section">
            <div className="modbus-section-title">
              <span>{t("modbusClient.simulatorRunning")}</span>
              <button
                className="icon-button"
                title={t("modbusClient.stopServer")}
                onClick={handleStopServer}
              >
                <Stop size={16} />
              </button>
            </div>
            <div className="modbus-server-status">
              <span>
                {t("modbusClient.listeningOn")} <strong>{server.bindAddress}</strong>
              </span>
              <span>{t("modbusClient.connections", { count: server.connectionCount })}</span>
              <span>{t("modbusClient.requests", { count: server.requestCount })}</span>
            </div>
            {serverError && <div className="modbus-error">{serverError}</div>}
          </div>

          {/* Data-table editor */}
          <div className="modbus-section">
            <div className="modbus-section-title">{t("modbusClient.dataTable")}</div>
            <div className="modbus-form form-grid">
              <label>
                {t("modbusClient.store")}
                <select
                  value={tableKind}
                  onChange={(e) => {
                    setTableKind(e.target.value as ModbusRegisterKind);
                    setTableDirty(false);
                  }}
                >
                  {REGISTER_KINDS.map((k) => (
                    <option key={k.value} value={k.value}>
                      {REGISTER_KIND_LABELS[k.value]}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                {t("modbusClient.startAddress")}
                <input
                  type="number"
                  min={0}
                  max={65535}
                  value={tableStart}
                  onChange={(e) => {
                    setTableStart(parseInt(e.target.value, 10) || 0);
                    setTableDirty(false);
                  }}
                />
              </label>
              <label>
                {t("modbusClient.count")}
                <input
                  type="number"
                  min={1}
                  max={125}
                  value={tableCount}
                  onChange={(e) => {
                    setTableCount(parseInt(e.target.value, 10) || 1);
                    setTableDirty(false);
                  }}
                />
              </label>
              <button
                className="modbus-read-btn"
                title={t("modbusClient.rereadDataTable")}
                onClick={() =>
                  readBackTable(server.id, tableKind, tableStart, tableCount)
                }
              >
                <ArrowsClockwise size={14} /> {t("modbusClient.refresh")}
              </button>
              <button
                className="modbus-read-btn"
                onClick={handleApplyTable}
                disabled={!tableDirty || busy}
              >
                {t("modbusClient.apply")}
              </button>
            </div>
            {tableError && <div className="modbus-error">{tableError}</div>}
            <div className="modbus-table-wrap">
              <table className="modbus-table">
                <thead>
                  <tr>
                    <th>{t("modbusClient.address")}</th>
                    <th>{t("modbusClient.value")}</th>
                  </tr>
                </thead>
                <tbody>
                  {tableValues.map((v, i) => {
                    const addr = tableStart + i;
                    const isCoilKind =
                      tableKind === "coil" || tableKind === "discrete";
                    return (
                      <tr key={addr}>
                        <td>{addr}</td>
                        <td>
                          {isCoilKind ? (
                            <select
                              className="modbus-cell-input"
                              value={v ? "1" : "0"}
                              onChange={(e) => setTableCell(i, e.target.value)}
                            >
                              <option value="1">{t("modbusClient.on")}</option>
                              <option value="0">{t("modbusClient.off")}</option>
                            </select>
                          ) : (
                            <input
                              className="modbus-cell-input mono"
                              type="text"
                              value={`0x${v
                                .toString(16)
                                .toUpperCase()
                                .padStart(4, "0")}`}
                              onChange={(e) => setTableCell(i, e.target.value)}
                            />
                          )}
                        </td>
                      </tr>
                    );
                  })}
                  {tableValues.length === 0 && (
                    <tr>
                      <td colSpan={2} className="modbus-empty">
                        {t("modbusClient.noValuesLoaded")}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>

          {/* Server frame log */}
          <div className="modbus-section modbus-frame-log-section">
            <div className="modbus-section-title">
              <span>{t("modbusClient.rawFrameLog")}</span>
              <button
                className={`icon-button${showFrameFields ? " active" : ""}`}
                title={t("modbusClient.toggleFieldDetails")}
                onClick={() => setShowFrameFields((v) => !v)}
              >
                <ListBullets size={14} />
              </button>
              <button
                className="icon-button"
                title={t("modbusClient.clearLog")}
                onClick={handleClearServerFrameLog}
              >
                <Trash size={14} />
              </button>
            </div>
            <div className="modbus-frame-log" ref={serverFrameLogRef}>
              {serverFrameLog.length === 0 ? (
                <div className="modbus-empty">{t("modbusClient.noFramesYet")}</div>
              ) : (
                serverFrameLog.map(renderFrameRow)
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
