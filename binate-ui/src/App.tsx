import { useState, useEffect, useRef, useCallback, useMemo } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { setLanguage } from "./i18n";
import {
  ClockCounterClockwise,
  Lightning,
  Eraser,
  FileArrowUp,
  SpeakerHigh,
  SpeakerSlash,
  MagnifyingGlassPlus,
  MagnifyingGlassMinus,
  HashStraight,
  Waveform,
  FileCode,
  FileText,
  Command,
  List,
  PlugsConnected,
  Globe,
  Terminal as TerminalIcon,
  ArrowsLeftRight,
  Play,
  Stop,
  Pause,
  Warning,
  ArrowsDownUp,
  Gear,
  ArrowsClockwise,
  Broadcast,
  HardDrives,
  Plus,
} from "@phosphor-icons/react";
import "@xterm/xterm/css/xterm.css";

/** How long the "driven by an outside client" indicator stays lit after the
 *  last client detaches. Matches the legacy SwiftUI app, and keeps a one-shot
 *  `binate send` from being invisible (gh #182). */
const DRIVEN_LINGER_MS = 3000;

/** How often to look for sessions owned by other processes (gh #186).
 *  Slow on purpose: a sweep costs one socket round-trip per live session, and
 *  external sessions appear when a user starts one, not by the millisecond. */
const EXTERNAL_SWEEP_INTERVAL_MS = 5000;


import Sidebar, {
  SessionInfo,
  isModbusSessionType,
  SIDEBAR_AUTO_RAIL_BREAKPOINT,
  SIDEBAR_DEFAULT_WIDTH,
  clampSidebarWidth,
  nextSidebarMode,
  normalizeSidebarMode,
} from "./components/Sidebar";
import TabStrip from "./components/TabStrip";
import StatusBar from "./components/StatusBar";
import ConnectionDialog, {
  ConnectionConfig,
} from "./components/ConnectionDialog";
import HexView from "./components/HexView";
import DecoderPane from "./components/DecoderPane";
import ScriptPanel from "./components/ScriptPanel";
import MacroList from "./components/MacroList";
import MacroEditor from "./components/MacroEditor";
import TransferProgress from "./components/TransferProgress";
import TransferDialog from "./components/TransferDialog";
import RouterView from "./components/RouterView";
import ModbusClientPanel from "./components/ModbusClientPanel";
import ExternalSessionPane from "./components/ExternalSessionPane";
import {
  mergeExternalSessions,
  type DiscoveryResult,
} from "./utils/externalSessions";
import ResizableSplitter from "./components/ResizableSplitter";
import SettingsPanel, { AppSettings } from "./components/SettingsPanel";
import {
  dismissSettingsSaveError,
  persistSettings,
  settingsFromBroadcast,
  useSettingsSaveError,
} from "./settingsSync";
import {
  applyTheme,
  resolveMode,
  sameThemePrefs,
  themePrefsOf,
  xtermTheme,
  type ThemePreferences,
} from "./theme";
import {
  reconcileSessions,
  resolveSelection,
  upsertSession,
  type BackendSession,
} from "./utils/sessions";
import usePanelVisibility from "./hooks/usePanelVisibility";
import useSerialControls from "./hooks/useSerialControls";
import useKeyboardShortcuts from "./hooks/useKeyboardShortcuts";
import useViewportNarrow from "./hooks/useViewportNarrow";
import useElementWidth from "./hooks/useElementWidth";
import { platformDefaultKeybindings, resolveKeybindings } from "./keybindings";
import {
  PANE_MIN_WIDTH,
  SCRIPT_PANEL_DEFAULT_HEIGHT,
  TOOLBAR_ACTIONS_MIN_WIDTH,
  TOOLBAR_LABELS_MIN_WIDTH,
} from "./layout";
import { FONT_SIZE_EVENT } from "./hooks/useViewerMetrics";
import ActivityPanel from "./components/ActivityPanel";
import ToolbarOverflow, { ToolbarOverflowRow } from "./components/ToolbarOverflow";
import HomeLauncher from "./components/HomeLauncher";
import AlertBanner from "./components/AlertBanner";
import ProfileManager, {
  configFromProfile,
  type ConnectionProfile,
  type ProfileSettings,
} from "./components/ProfileManager";
import { recentFromConfig, withRecent, type RecentConnection } from "./recents";

const LINE_ENDING_CYCLE = ["raw", "cr_to_crlf", "cr_to_lf", "lf_to_crlf"];

// ---------------------------------------------------------------------------
// Modbus connections as sessions (gh #191)
//
// A Modbus client/server holds a real serial port or TCP listener for as long
// as it lives, so it belongs in the session list next to serial/SSH/router
// sessions. The two Rust registries (`modbus_sessions_list`,
// `modbus_server_status`) are flattened into `SessionInfo` here.
// ---------------------------------------------------------------------------

/** Subset of a `modbus_sessions_list` entry the session list needs. */
interface ModbusClientListEntry {
  id: string;
  name?: string;
  config?: {
    transportType?: string;
    serialPort?: string;
    serialConfig?: { baud_rate?: number };
    tcpHost?: string;
    tcpPort?: number;
  };
  connected?: boolean;
}

/** Subset of a `modbus_server_status` entry the session list needs. */
interface ModbusServerListEntry {
  id: string;
  name?: string;
  bindAddress?: string;
  running?: boolean;
}

const MODBUS_TRANSPORT_LABELS: Record<string, string> = {
  serialRtu: "RTU",
  serialAscii: "ASCII",
  tcp: "TCP",
  tcpTunnel: "TCP Tunnel",
};

/** Subtitle: "RTU /dev/cu.usbserial-X @ 19200" or "TCP 10.0.0.5:502". */
export function modbusClientToSessionInfo(entry: ModbusClientListEntry): SessionInfo {
  const cfg = entry.config ?? {};
  const transport = MODBUS_TRANSPORT_LABELS[cfg.transportType ?? ""] ?? "Modbus";
  const isSerial =
    cfg.transportType === "serialRtu" || cfg.transportType === "serialAscii";
  const baud = cfg.serialConfig?.baud_rate ?? 0;
  const endpoint = isSerial
    ? cfg.serialPort || "—"
    : `${cfg.tcpHost || "?"}:${cfg.tcpPort ?? 502}`;
  return {
    id: entry.id,
    sessionType: "modbus",
    portName: entry.name || endpoint,
    baudRate: isSerial ? baud : 0,
    connected: entry.connected !== false,
    subtitle: isSerial
      ? `${transport} ${endpoint} @ ${baud}`
      : `${transport} ${endpoint}`,
  };
}

export function modbusServerToSessionInfo(entry: ModbusServerListEntry): SessionInfo {
  const endpoint = entry.bindAddress || "—";
  return {
    id: entry.id,
    sessionType: "modbus-server",
    portName: entry.name || endpoint,
    baudRate: 0,
    connected: entry.running !== false,
    subtitle: `TCP Server ${endpoint}`,
  };
}

function App() {
  const { t } = useTranslation();
  const termRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  // Echo outgoing TX to the terminal in gray (terminal-only — does not touch hex/logger).
  // Ref so the long-lived term.onData closure always reads the current value.
  const echoTxGrayRef = useRef(false);


  const [connected, setConnected] = useState(false);
  const [txBytes, setTxBytes] = useState(0);
  const [rxBytes, setRxBytes] = useState(0);
  // Cumulative bytes shed from the terminal display under back-pressure at
  // extreme baud (recording is never dropped). Surfaced as a status indicator.
  const [displayDropped, setDisplayDropped] = useState(0);
  const [portName, setPortName] = useState("");
  const [baudRate, setBaudRate] = useState(115200);
  const [sessionType, setSessionType] = useState<string>("serial");
  const serial = useSerialControls(terminalRef);
  const {
    dtr, setDtr, rts, setRts, lineEnding, localEcho, fontSize,
    sendingFile, sendFileProgress, logging, logTimestamped, setLogTimestamped,
    handleToggleDtr, handleToggleRts, handleBreak,
    handleLineEndingChange, handleToggleEcho, handleFontSizeChange,
    handleSendFile, handleLogToggle, setSendFileProgress,
    localEchoRef, applyAppSettings,
  } = serial;

  const panels = usePanelVisibility();
  const {
    showDialog, setShowDialog,
    sidebarMode, setSidebarMode,
    showHexView,
    showDecoder,
    showActivity,
    showScript,
    terminalPaneWidth, setTerminalPaneWidth,
    scriptPanelHeight, setScriptPanelHeight,
    showMacroList, setShowMacroList,
    showMacroEditor, setShowMacroEditor,
    setShowRouter,
    showModbus, setShowModbus,
    toggleHexView, toggleDecoder, toggleActivity, toggleScript, toggleMacroList,
    applyPanelSettings,
  } = panels;
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  // Bumped after App closes a Modbus entry from the sidebar/tab so the panel
  // re-reads its own lists (gh #191).
  const [modbusRefresh, setModbusRefresh] = useState(0);

  // Bumped whenever the MacroEditor saves/deletes a macro, so the toolbar
  // MacroList popover re-fetches its cached list immediately (gh #120).
  const [macrosRefresh, setMacrosRefresh] = useState(0);

  // Router-specific panel state (lifted from RouterView so top toolbar can control it)
  const [routerShowHex, setRouterShowHex] = useState(false);
  const [routerShowDecoder, setRouterShowDecoder] = useState(false);
  const [selectedSession, setSelectedSession] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const settingsSaveError = useSettingsSaveError();
  const [showTransferDialog, setShowTransferDialog] = useState(false);
  const [layout, setLayout] = useState<string>("sidebar");
  const [sidebarWidth, setSidebarWidth] = useState<number>(SIDEBAR_DEFAULT_WIDTH);
  // Theme is a mode plus a named theme per appearance (gh #181), not a single
  // enum — so it is held as the settings slice rather than one string.
  const [themePrefs, setThemePrefs] = useState<ThemePreferences>({ mode: "dark" });
  const [keybindings, setKeybindings] = useState<Record<string, string>>(platformDefaultKeybindings);

  // Home-screen launcher state (gh #240). `appSettings` is kept whole rather
  // than destructured because the launcher connects a detected port at the
  // user's serial defaults, and those are five separate fields.
  const [recents, setRecents] = useState<RecentConnection[]>([]);
  const [appSettings, setAppSettings] = useState<AppSettings | null>(null);

  // The connection profile manager (gh #340): opened from the home screen's
  // saved profiles, or by "Save as Profile" on a session, which hands it the
  // session's settings as `draft`. Closing it bumps `profilesRevision` so the
  // launcher re-reads a list that may have been renamed or pruned.
  const [profileManager, setProfileManager] = useState<{ draft?: ProfileSettings } | null>(null);
  const [profilesRevision, setProfilesRevision] = useState(0);
  // The framing each serial session was opened with, by session id. The
  // session list carries only port and baud, and a profile needs all of it.
  const serialConfigs = useRef(new Map<string, ProfileSettings>());

  // Load persisted settings once on mount. Panel visibility — including the
  // sessions-pane mode — is seeded by usePanelVisibility, which owns both
  // halves of that round trip (gh #193). Only layout, theme and the pane width
  // are read here.
  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => {
        if (s && typeof s.layout === "string") setLayout(s.layout);
        if (s) setThemePrefs((prev) => {
          const next = themePrefsOf(s);
          return sameThemePrefs(prev, next) ? prev : next;
        });
        if (s && typeof s.sidebar_width === "number") {
          setSidebarWidth(clampSidebarWidth(s.sidebar_width));
        }
        if (s) {
          setAppSettings(s);
          setRecents(s.recent_connections ?? []);
        }
      })
      .catch(() => {});
  }, []);

  // The pane *mode* persists through usePanelVisibility's write-back effect
  // (gh #193) — these only move the state. The *width* is committed once when a
  // drag ends, through the same shared writer, so it can't race the debounced
  // panel write the way a read-modify-write of the whole struct would.
  const handleCycleSidebar = useCallback(() => {
    setSidebarMode(nextSidebarMode(sidebarMode));
  }, [sidebarMode, setSidebarMode]);

  const handleExpandSidebar = useCallback(() => {
    setSidebarMode("expanded");
  }, [setSidebarMode]);

  const handleSidebarResizeCommit = useCallback(
    (w: number) => {
      const clamped = clampSidebarWidth(w);
      setSidebarWidth(clamped);
      persistSettings({ sidebar_width: clamped });
    },
    []
  );

  // Apply the persisted terminal-appearance settings (font size, font family,
  // scrollback) to the live xterm instance. App owns the terminal lifecycle, so
  // it is the single place these xterm options are written. `font_family` is a
  // single family name; wrap it with the historical fallback chain so a missing
  // font still renders in a monospace face.
  const applyTerminalSettings = useCallback((s: AppSettings) => {
    const term = terminalRef.current;
    if (!term) return;
    if (typeof s.font_size === "number") {
      term.options.fontSize = s.font_size;
      // Publish it so the hex and decoder panes can size themselves from the
      // same number (gh #237). The stepper sits above all three viewers but
      // used to move only this one. A CSS custom property plus an event is the
      // pattern `readToken`/`useThemeSignal` already established here.
      document.documentElement.style.setProperty(
        "--terminal-font-size",
        `${s.font_size}px`,
      );
      window.dispatchEvent(new Event(FONT_SIZE_EVENT));
    }
    if (typeof s.font_family === "string" && s.font_family) {
      term.options.fontFamily =
        `'${s.font_family}', 'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace`;
    }
    if (typeof s.scrollback === "number") term.options.scrollback = s.scrollback;
    // Font metrics change the cell size, so re-fit the rows/cols.
    fitAddonRef.current?.fit();
  }, []);

  const handleSettingsChanged = useCallback((s: AppSettings) => {
    if (s && typeof s.layout === "string") setLayout(s.layout);
    if (s) setThemePrefs((prev) => {
      const next = themePrefsOf(s);
      return sameThemePrefs(prev, next) ? prev : next;
    });
    // Keep the sessions pane in step with Settings edits and Reset to Defaults.
    if (s && typeof s.sidebar_mode === "string") {
      setSidebarMode(normalizeSidebarMode(s.sidebar_mode));
    }
    if (s && typeof s.sidebar_width === "number") {
      setSidebarWidth(clampSidebarWidth(s.sidebar_width));
    }
    // Recents ride the same path, so Reset to Defaults empties the home screen
    // rather than leaving it showing history the settings file no longer has.
    if (s) {
      setAppSettings(s);
      setRecents(s.recent_connections ?? []);
      setKeybindings(resolveKeybindings(s.keybindings));
      setLanguage(s.language);
    }
    echoTxGrayRef.current = s.echo_tx_gray;
    // Drive the live terminal + keep the toolbar's source-of-truth state in sync
    // (font size, font family, scrollback, local echo, line ending). Covers both
    // individual Settings changes and Reset to Defaults.
    applyTerminalSettings(s);
    applyAppSettings(s);
    // Panel visibility too, so Settings → Reset to Defaults puts the workspace
    // back to the default layout instead of leaving the live panels stale
    // against what was just written to disk (gh #193).
    applyPanelSettings(s);
  }, [applyTerminalSettings, applyAppSettings, applyPanelSettings]);

  // Apply the active theme to <html data-theme>, push it to the live xterm
  // canvas, and (in "system" mode) follow OS light/dark changes. Token-driven
  // chrome re-themes via CSS alone; this covers the runtime-color consumers.
  useEffect(() => {
    applyTheme(themePrefs);
    if (terminalRef.current) terminalRef.current.options.theme = xtermTheme();
    // Only "system" needs to track the OS; a pinned mode never changes underfoot.
    if (
      resolveMode(themePrefs) !== "system" ||
      typeof window === "undefined" ||
      !window.matchMedia
    ) {
      return;
    }
    const mq = window.matchMedia("(prefers-color-scheme: light)");
    const onSystemChange = () => {
      applyTheme(themePrefs);
      if (terminalRef.current) terminalRef.current.options.theme = xtermTheme();
    };
    mq.addEventListener("change", onSystemChange);
    return () => mq.removeEventListener("change", onSystemChange);
  }, [themePrefs]);

  const handleRenameSession = useCallback((id: string, name: string) => {
    setSessions((prev) =>
      prev.map((sess) => (sess.id === id ? { ...sess, customName: name } : sess))
    );
  }, []);
  const macroButtonRef = useRef<HTMLButtonElement>(null);
  const selectedSessionRef = useRef<string | null>(null);

  // Keep ref in sync
  useEffect(() => {
    selectedSessionRef.current = selectedSession;
  }, [selectedSession]);

  // Merge a backend session list into the UI list. The backend owns which
  // sessions exist; the UI keeps its local decorations (renames) and its own
  // router pseudo-sessions. See utils/sessions.ts (gh #178).
  const applySessionList = useCallback((rows: BackendSession[]) => {
    setSessions((prev) => reconcileSessions(prev, rows));
  }, []);

  // Keep the selection pointing at a session that still exists. Split out of
  // applySessionList because a state updater must stay pure — StrictMode calls
  // it twice, so side effects belong here.
  useEffect(() => {
    const next = resolveSelection(sessions, selectedSession);
    if (next === selectedSession) return;
    const target = sessions.find((s) => s.id === next) || null;
    setSelectedSession(next);
    setConnected(target?.connected ?? false);
    setPortName(target?.portName ?? "");
    setBaudRate(target?.baudRate ?? 115200);
    setSessionType(target?.sessionType || "serial");
  }, [sessions, selectedSession]);

  // Hydrate from the backend registry on mount and follow it from then on.
  // Without this the UI only ever knows about sessions *this window* created,
  // so a CLI/MCP session is invisible and a reload shows an empty sidebar
  // (gh #178).
  useEffect(() => {
    invoke<BackendSession[]>("list_sessions")
      .then((rows) => applySessionList(rows || []))
      .catch(() => {});

    const unlisten = listen<BackendSession[]>("sessions-changed", (event) => {
      applySessionList(event.payload || []);
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, [applySessionList]);

  // Sessions living in *other* processes — a `binate direct` started while the
  // app was down, or with --standalone (gh #186). They can't arrive through
  // `sessions-changed`, because no one here creates or closes them; the only
  // way to know is to go look, so sweep on a slow interval and whenever the
  // window regains focus (the moment a user is most likely to care).
  //
  // The sweep probes with `ping`, which deliberately does not count as a
  // driving client — polling with `session_info` would leave every session's
  // gh #182 indicator permanently lit.
  useEffect(() => {
    let cancelled = false;
    const sweep = () => {
      invoke<DiscoveryResult>("discover_external_sessions")
        .then((result) => {
          if (cancelled) return;
          setSessions((prev) => mergeExternalSessions(prev, result?.sessions || []));
        })
        .catch(() => {});
    };

    sweep();
    const timer = setInterval(sweep, EXTERNAL_SWEEP_INTERVAL_MS);
    window.addEventListener("focus", sweep);
    return () => {
      cancelled = true;
      clearInterval(timer);
      window.removeEventListener("focus", sweep);
    };
  }, []);

  // Which sessions are currently being driven by an outside client — a script,
  // the `binate` CLI, or an agent over MCP (gh #182).
  //
  // The linger matters: a one-shot `binate send` attaches and detaches in
  // milliseconds, so without it the indicator would flicker or never be seen at
  // all. The Swift app held it for 3s after the last client left; same here.
  const [drivenSessions, setDrivenSessions] = useState<Record<string, boolean>>({});
  const drivenTimers = useRef<Record<string, ReturnType<typeof setTimeout>>>({});

  const markDriven = useCallback((sessionId: string, clientCount: number) => {
    const timers = drivenTimers.current;
    if (timers[sessionId]) {
      clearTimeout(timers[sessionId]);
      delete timers[sessionId];
    }
    if (clientCount > 0) {
      setDrivenSessions((prev) => (prev[sessionId] ? prev : { ...prev, [sessionId]: true }));
      return;
    }
    timers[sessionId] = setTimeout(() => {
      delete timers[sessionId];
      setDrivenSessions((prev) => {
        if (!prev[sessionId]) return prev;
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
    }, DRIVEN_LINGER_MS);
  }, []);

  useEffect(() => {
    const unlisten = listen<{ sessionId: string; clientCount: number }>(
      "session-clients-changed",
      (event) => {
        const { sessionId, clientCount } = event.payload || ({} as never);
        if (!sessionId) return;
        setSessions((prev) =>
          prev.map((sess) => (sess.id === sessionId ? { ...sess, clientCount } : sess))
        );
        markDriven(sessionId, clientCount);
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, [markDriven]);

  // Clear pending linger timers on unmount so they can't fire into a dead tree.
  useEffect(() => {
    const timers = drivenTimers.current;
    return () => {
      Object.values(timers).forEach(clearTimeout);
    };
  }, []);

  // Sessions decorated with the lingering "driven" flag for display. Kept out
  // of `sessions` itself so the backend-owned clientCount stays the truth.
  const displaySessions = useMemo(
    () =>
      sessions.map((sess) =>
        drivenSessions[sess.id] || (sess.clientCount ?? 0) > 0
          ? { ...sess, driven: true }
          : sess
      ),
    [sessions, drivenSessions]
  );

  // Settings live in one process but each window renders its own copy, so a
  // change made elsewhere has to be pulled in or the windows drift (gh #178).
  useEffect(() => {
    const unlisten = listen<AppSettings>("settings-changed", (event) => {
      const changed = event.payload && settingsFromBroadcast(event.payload);
      if (changed) handleSettingsChanged(changed);
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, [handleSettingsChanged]);

  // Apply the persisted UI language on startup so the app opens in the user's
  // chosen locale (i18n initializes to English by default).
  useEffect(() => {
    invoke<{ language?: string }>("get_settings")
      .then((s) => setLanguage(s.language))
      .catch(() => {});
  }, []);

  // Load persisted keyboard shortcuts on mount.
  useEffect(() => {
    invoke<{ keybindings?: Record<string, string> }>("get_settings")
      .then((s) => setKeybindings(resolveKeybindings(s?.keybindings)))
      .catch(() => {});
  }, []);

  // Auto-reconnect is per session and off by default (gh #183). Tracked here
  // so the toolbar can reflect it; the backend owns the actual retry loop.
  const [autoReconnect, setAutoReconnect] = useState(false);
  const [reconnectAttempt, setReconnectAttempt] = useState(0);

  // Follow the selected session — the flag belongs to the session, not the window.
  useEffect(() => {
    if (!selectedSession) {
      setAutoReconnect(false);
      setReconnectAttempt(0);
      return;
    }
    invoke<boolean>("get_auto_reconnect", { sessionId: selectedSession })
      // Strictly a boolean: it drives `aria-pressed`, and anything else there
      // (an empty IPC reply) renders an invalid `aria-pressed=""` (gh #322).
      .then((on) => setAutoReconnect(on === true))
      .catch(() => setAutoReconnect(false));
    setReconnectAttempt(0);
  }, [selectedSession]);

  const handleToggleAutoReconnect = useCallback(() => {
    const next = !autoReconnect;
    setAutoReconnect(next);
    invoke("set_auto_reconnect", {
      sessionId: selectedSession,
      enabled: next,
    }).catch(() => setAutoReconnect(!next));
  }, [autoReconnect, selectedSession]);

  // Session type flags for conditional toolbar rendering
  const hasSession = sessions.length > 0 && selectedSession !== null;
  // A session owned by another process (gh #186). Everything the serial
  // toolbar and status bar offer — send, break, DTR/RTS, logging, transfers —
  // belongs to the process that opened the port, so an external selection is
  // treated like Modbus (gh #191): its own pane, and none of the serial chrome
  // behind it. Computed before the type flags because they depend on it.
  const selectedSessionRow =
    selectedSession !== null ? sessions.find((s) => s.id === selectedSession) ?? null : null;
  const isExternalSelected = selectedSessionRow?.external === true;
  const isSerialSession = hasSession && sessionType === "serial" && !isExternalSelected;
  const isProcessSession =
    hasSession && (sessionType === "ssh" || sessionType === "shell") && !isExternalSelected;
  const isRouterSession = hasSession && sessionType === "router";
  const isModbusSession = hasSession && isModbusSessionType(sessionType);
  const hasTerminal = isSerialSession || isProcessSession;
  // The Modbus panel owns the content area either because a Modbus session is
  // selected, or because the user opened it standalone to make a new
  // connection (no Modbus session exists yet) — gh #191.
  const showModbusPanel = isModbusSession || showModbus;

  // Merge the two Modbus registries into the session list the sidebar / tab
  // strip renders. Serial/SSH/shell/router entries are left untouched; the
  // Modbus slice is replaced wholesale on every refresh.
  const refreshModbusSessions = useCallback(async () => {
    const entries: SessionInfo[] = [];
    try {
      const list = await invoke<ModbusClientListEntry[]>("modbus_sessions_list");
      if (Array.isArray(list)) entries.push(...list.map(modbusClientToSessionInfo));
    } catch {
      // Backend unavailable — leave the Modbus slice empty.
    }
    try {
      const servers = await invoke<ModbusServerListEntry[]>("modbus_server_status");
      if (Array.isArray(servers)) entries.push(...servers.map(modbusServerToSessionInfo));
    } catch {
      // Same.
    }
    setSessions((prev) => {
      const others = prev.filter((s) => !isModbusSessionType(s.sessionType));
      const previousModbus = prev.filter((s) => isModbusSessionType(s.sessionType));
      // Preserve any user rename across refreshes.
      const merged = entries.map((e) => {
        const existing = previousModbus.find((p) => p.id === e.id);
        return existing?.customName ? { ...e, customName: existing.customName } : e;
      });
      // Bail out when nothing changed so the polling tick doesn't churn
      // `sessions` identity (and re-render every consumer) every interval.
      if (JSON.stringify(previousModbus) === JSON.stringify(merged)) return prev;
      return [...others, ...merged];
    });
  }, []);

  // A Modbus session disconnected from inside the panel (or by the CLI / MCP)
  // vanishes from the poll above and can leave the selection dangling — fall
  // back to whatever session remains (gh #191).
  useEffect(() => {
    if (!selectedSession) return;
    if (sessions.some((s) => s.id === selectedSession)) return;
    const next = sessions[0] ?? null;
    setSelectedSession(next?.id ?? null);
    setConnected(next?.connected ?? false);
    setPortName(next?.portName ?? "");
    setBaudRate(next?.baudRate ?? 0);
    setSessionType(next?.sessionType || "serial");
  }, [sessions, selectedSession]);

  // Poll for Modbus connections opened/closed outside the panel (CLI, MCP, or
  // the panel itself while it isn't mounted).
  useEffect(() => {
    refreshModbusSessions();
    const id = setInterval(refreshModbusSessions, 2000);
    return () => clearInterval(id);
  }, [refreshModbusSessions]);

  // Initialize terminal
  useEffect(() => {
    if (!termRef.current) return;

    const term = new Terminal({
      cursorBlink: true,
      fontFamily: "'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace",
      fontSize: 14,
      scrollback: 10000,
      theme: xtermTheme(),
    });

    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(termRef.current);
    fitAddon.fit();

    terminalRef.current = term;
    fitAddonRef.current = fitAddon;

    const resizeObserver = new ResizeObserver(() => {
      fitAddon.fit();
      // Send resize event to backend for PTY sessions
      const cols = term.cols;
      const rows = term.rows;
      if (selectedSessionRef.current) {
        invoke("resize_terminal", {
          cols,
          rows,
          sessionId: selectedSessionRef.current,
        }).catch(() => {});
      }
    });
    resizeObserver.observe(termRef.current);

    term.onData((data) => {
      // Echo typed data to the terminal before sending. "Echo TX as gray" takes
      // precedence over plain local echo so we never double-echo: gray wins, then
      // SGR-reset back to the default foreground. Either way this is terminal-only —
      // the bytes still go to the device via send_data, which feeds hex/logger.
      if (echoTxGrayRef.current) {
        term.write(`\x1b[90m${data}\x1b[39m`);
      } else if (localEchoRef.current) {
        term.write(data);
      }
      invoke("send_data", { data }).catch(() => {});
    });

    // Terminal title from OSC escape sequences
    term.onTitleChange((title) => {
      if (title) {
        document.title = `Binate \u2014 ${title}`;
      }
    });

    // Send resize on terminal resize (e.g., xterm reflow)
    term.onResize?.(({ cols, rows }: { cols: number; rows: number }) => {
      if (selectedSessionRef.current) {
        invoke("resize_terminal", {
          cols,
          rows,
          sessionId: selectedSessionRef.current,
        }).catch(() => {});
      }
    });

    term.writeln("\x1b[1;36mBinate\x1b[0m \u2014 Terminal\r\n");

    return () => {
      resizeObserver.disconnect();
      term.dispose();
    };
  }, []);

  // Load persisted terminal settings on startup: echo-TX-as-gray plus the live
  // xterm appearance (font size, font family, scrollback). This effect is
  // declared after the terminal-init effect, so terminalRef is populated by the
  // time it runs.
  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => {
        echoTxGrayRef.current = s.echo_tx_gray;
        applyTerminalSettings(s);
      })
      .catch(() => {});
  }, [applyTerminalSettings]);

  // Listen for serial data from backend (now includes sessionId)
  useEffect(() => {
    const unlisten = listen<any>("serial-rx", (event) => {
      const payload = event.payload;
      // Only show data for the currently selected session
      if (typeof payload === "object" && payload.sessionId) {
        if (payload.sessionId === selectedSession) {
          terminalRef.current?.write(payload.data);
        }
      } else {
        // Legacy format fallback
        terminalRef.current?.write(typeof payload === "string" ? payload : payload.data);
      }
    });

    const unlistenProgress = listen<any>("send-file-progress", (event) => {
      setSendFileProgress({
        sent: event.payload.sent,
        total: event.payload.total,
      });
    });

    const unlistenStatus = listen<any>("session-status", (event) => {
      const s = event.payload;
      const statusSessionId = s.sessionId;

      // Upsert, don't map. A status tick for a session this window has never
      // seen means the list is stale — mapping silently discarded it, which is
      // how CLI/MCP sessions stayed invisible even though the backend was
      // faithfully broadcasting about them (gh #178).
      setSessions((prev) => {
        if (prev.some((sess) => sess.id === statusSessionId)) {
          return prev.map((sess) =>
            sess.id === statusSessionId
              ? { ...sess, connected: s.connected }
              : sess
          );
        }
        return [
          ...prev,
          {
            id: statusSessionId,
            sessionType: s.sessionType || "serial",
            portName: s.port || "",
            baudRate: s.baud || 115200,
            connected: s.connected,
          },
        ];
      });

      // Only update global status indicators for the selected session
      if (statusSessionId === selectedSession) {
        setReconnectAttempt(s.reconnecting ? s.reconnect_attempt || 0 : 0);
        setConnected(s.connected);
        // A device can come back under another name (gh #302).
        if (s.port) setPortName(s.port);
        setTxBytes(s.bytes_sent || 0);
        setRxBytes(s.bytes_received || 0);
        setDisplayDropped(s.display_dropped_bytes || 0);
      }
    });

    return () => {
      unlisten.then((f) => f());
      unlistenProgress.then((f) => f());
      unlistenStatus.then((f) => f());
    };
  }, [selectedSession]);

  /**
   * Record a successful connection at the front of the recents list (gh #240).
   *
   * Called only after the connect resolves — a recent is an offer to reopen
   * something, and offering a device that refused to open is worse than an
   * empty list. Writes through `persistSettings`, which sends the whole
   * `AppSettings` struct, so this must never assemble one from a local cache
   * (gh #193). The backend bounds and de-duplicates what it receives.
   */
  const rememberConnection = useCallback((config: ConnectionConfig) => {
    const entry = recentFromConfig(config);
    if (!entry) return;
    setRecents((prev) => {
      const next = withRecent(prev, entry);
      persistSettings({ recent_connections: next });
      return next;
    });
  }, []);

  const handleConnect = useCallback(
    async (config: ConnectionConfig) => {
      try {
        let sessionId: string;
        let newSession: SessionInfo;

        if (config.type === "router") {
          // Router mode: start the router engine, add as a session
          await invoke("router_start", {
            config: {
              port_a: config.portA,
              port_b: config.portB,
              config_a: {
                baud_rate: config.baudA || 115200,
                data_bits: config.dataBitsA || 8,
                stop_bits: config.stopBitsA || 1,
                parity: config.parityA || "none",
                flow_control: config.flowControlA || "none",
              },
              config_b: {
                baud_rate: config.baudB || 115200,
                data_bits: config.dataBitsB || 8,
                stop_bits: config.stopBitsB || 1,
                parity: config.parityB || "none",
                flow_control: config.flowControlB || "none",
              },
              auto_start: true,
            },
          });
          const routerSessionId = `router-${Date.now()}`;
          const portAShort = (config.portA || "?").split("/").pop() || "?";
          const portBShort = (config.portB || "?").split("/").pop() || "?";
          newSession = {
            id: routerSessionId,
            sessionType: "router",
            portName: `${portAShort} \u2194 ${portBShort}`,
            baudRate: config.baudA || 115200,
            connected: true,
          };
          setSessions((prev) => upsertSession(prev, newSession));
          setSelectedSession(routerSessionId);
          setSessionType("router");
          setConnected(true);
          setShowRouter(true);
          setShowModbus(false);
          setShowDialog(false);
          rememberConnection(config);
          return;
        }

        if (config.type === "shell") {
          sessionId = await invoke<string>("connect_shell");
          newSession = {
            id: sessionId,
            sessionType: "shell",
            portName: "Local Shell",
            baudRate: 0,
            connected: true,
          };
        } else if (config.type === "ssh") {
          sessionId = await invoke<string>("connect_ssh", {
            host: config.host,
            port: config.sshPort,
            username: config.username,
            identityFile: config.identityFile || null,
          });
          newSession = {
            id: sessionId,
            sessionType: "ssh",
            portName: `${config.username}@${config.host}`,
            baudRate: 0,
            connected: true,
          };
        } else {
          sessionId = await invoke<string>("connect", {
            port: config.port,
            baud: config.baud,
            dataBits: config.dataBits,
            stopBits: config.stopBits,
            parity: config.parity,
            flowControl: config.flowControl,
          });
          newSession = {
            id: sessionId,
            sessionType: "serial",
            portName: config.port,
            baudRate: config.baud,
            connected: true,
          };
          serialConfigs.current.set(sessionId, {
            port: config.port,
            baud: config.baud,
            dataBits: config.dataBits,
            stopBits: config.stopBits,
            parity: config.parity,
            flowControl: config.flowControl,
          });
        }

        // Clear terminal for fresh session
        terminalRef.current?.reset();

        setSessions((prev) => upsertSession(prev, newSession));
        setSelectedSession(sessionId);
        setConnected(true);
        setPortName(newSession.portName);
        setBaudRate(newSession.baudRate);
        setSessionType(newSession.sessionType || "serial");
        setTxBytes(0);
        setRxBytes(0);
        setDtr(true);
        setRts(true);
        setShowModbus(false);
        setShowDialog(false);
        rememberConnection(config);

        // Send initial resize for PTY sessions
        if (config.type !== "serial" && terminalRef.current) {
          const cols = terminalRef.current.cols;
          const rows = terminalRef.current.rows;
          invoke("resize_terminal", { cols, rows, sessionId }).catch(() => {});
        }
      } catch (e: any) {
        alert(t("app.connectionFailed", { error: String(e) }));
      }
    },
    [rememberConnection]
  );

  const handleSelectSession = useCallback(
    async (id: string) => {
      setSelectedSession(id);
      const session = sessions.find((s) => s.id === id);
      const type = session?.sessionType || "serial";

      // Selecting any session leaves the standalone Modbus connect form — the
      // panel is now driven by the selection, not a global toggle (gh #191).
      setShowModbus(false);

      // Modbus connections live in their own registry, so `select_session`
      // (which only knows the serial/PTY map) would just error.
      if (!isModbusSessionType(type)) {
        try {
          await invoke("select_session", { sessionId: id });
        } catch {
          // Ignore selection errors
        }
      }

      // Update status bar for the newly selected session
      if (session) {
        setConnected(session.connected);
        setPortName(session.portName);
        setBaudRate(session.baudRate);
        setSessionType(type);
      }
    },
    [sessions, setShowModbus]
  );

  const handleCloseSession = useCallback(
    async (id: string) => {
      // Update UI immediately — don't block on backend close which may hang
      // (PTY reader thread join can block if read syscall is stuck)
      const closingSession = sessions.find((s) => s.id === id);

      // Fire backend close without awaiting
      if (closingSession?.sessionType === "router") {
        invoke("router_stop").catch(() => {});
      } else if (closingSession?.sessionType === "modbus") {
        // Closing the sidebar/tab entry IS the disconnect (gh #191) — there's
        // no separate "hide the panel and forget about it" path any more.
        invoke("modbus_disconnect", { sessionId: id }).catch(() => {});
        setModbusRefresh((n) => n + 1);
      } else if (closingSession?.sessionType === "modbus-server") {
        invoke("modbus_server_stop", { serverId: id }).catch(() => {});
        setModbusRefresh((n) => n + 1);
      } else {
        invoke("close_session", { sessionId: id }).catch(() => {});
      }
      serialConfigs.current.delete(id);
      if (closingSession?.sessionType === "router") {
        setShowRouter(false);
      }
      setSessions((prev) => {
        const remaining = prev.filter((s) => s.id !== id);
        if (selectedSession === id) {
          if (remaining.length > 0) {
            const next = remaining[0];
            setSelectedSession(next.id);
            setConnected(next.connected);
            setPortName(next.portName);
            setBaudRate(next.baudRate);
            setSessionType(next.sessionType || "serial");
          } else {
            setSelectedSession(null);
            setConnected(false);
            setPortName("");
            setSessionType("serial");
          }
        }
        return remaining;
      });
      terminalRef.current?.writeln(
        `\r\n\x1b[33m${t("app.sessionClosed")}\x1b[0m\r\n`
      );
    },
    // `sessions` matters: the branch above dispatches on the closing session's
    // type, and Modbus entries arrive from a poll that doesn't change
    // `selectedSession` — without it the lookup reads a stale list (gh #191).
    [selectedSession, sessions, t]
  );

  /**
   * "Save as Profile" on a session row or tab (gh #340): open the profile
   * manager with its save form filled from that session. A session this window
   * opened has its full framing on record; one it didn't (a webview reload over
   * a live backend) has only port and baud, so the rest comes from the serial
   * defaults — the same ones a detected port on the home screen connects with.
   */
  const handleSaveProfile = useCallback(
    (id: string) => {
      const session = sessions.find((s) => s.id === id);
      if (!session) return;
      const draft = serialConfigs.current.get(id) ?? {
        port: session.portName,
        baud: session.baudRate,
        dataBits: appSettings?.default_data_bits ?? 8,
        stopBits: appSettings?.default_stop_bits ?? 1,
        parity: appSettings?.default_parity ?? "none",
        flowControl: appSettings?.default_flow_control ?? "none",
      };
      setProfileManager({ draft });
    },
    [sessions, appSettings]
  );

  const closeProfileManager = useCallback(() => {
    setProfileManager(null);
    setProfilesRevision((n) => n + 1);
  }, []);

  const handleProfileConnect = useCallback(
    (profile: ConnectionProfile) => {
      closeProfileManager();
      void handleConnect(configFromProfile(profile));
    },
    [closeProfileManager, handleConnect]
  );

  const handleClear = () => {
    terminalRef.current?.clear();
  };

  // Cycle through the open sessions (for next/prev shortcuts).
  const cycleSession = useCallback(
    (dir: 1 | -1) => {
      if (sessions.length < 2 || !selectedSession) return;
      const idx = sessions.findIndex((s) => s.id === selectedSession);
      if (idx === -1) return;
      const next = sessions[(idx + dir + sessions.length) % sessions.length];
      handleSelectSession(next.id);
    },
    [sessions, selectedSession, handleSelectSession]
  );

  // Run the macro assigned to a given Ctrl+N slot, if any.
  const runMacroSlot = useCallback(async (slot: number) => {
    try {
      const list = await invoke<{ id: string; shortcut_number: number | null }[]>(
        "macro_list"
      );
      const m = list.find((x) => x.shortcut_number === slot);
      if (m) await invoke("macro_run", { id: m.id });
    } catch {
      // Ignore — no macro bound or backend unavailable.
    }
  }, []);

  // Map action ids -> handlers for the global shortcut listener.
  const shortcutHandlers: Record<string, () => void> = {
    new_connection: () => setShowDialog(true),
    close_session: () => {
      if (selectedSession) handleCloseSession(selectedSession);
    },
    next_session: () => cycleSession(1),
    prev_session: () => cycleSession(-1),
    send_break: () => {
      if (connected && isSerialSession) handleBreak();
    },
    clear_terminal: handleClear,
    send_file: () => {
      if (connected && isSerialSession && !sendingFile) handleSendFile();
    },
    cycle_line_ending: () => {
      const idx = LINE_ENDING_CYCLE.indexOf(lineEnding);
      const next = LINE_ENDING_CYCLE[(idx + 1) % LINE_ENDING_CYCLE.length];
      handleLineEndingChange(next);
    },
    toggle_dtr: () => {
      if (connected && isSerialSession) handleToggleDtr();
    },
    toggle_rts: () => {
      if (connected && isSerialSession) handleToggleRts();
    },
    toggle_hex: toggleHexView,
    toggle_decoder: toggleDecoder,
    toggle_activity: toggleActivity,
    toggle_script: toggleScript,
    toggle_sidebar: handleCycleSidebar,
    open_settings: () => setShowSettings(true),
    toggle_logging: () => {
      if (connected && (hasTerminal || isRouterSession)) handleLogToggle();
    },
    open_macro_list: toggleMacroList,
    run_macro_1: () => runMacroSlot(1),
    run_macro_2: () => runMacroSlot(2),
    run_macro_3: () => runMacroSlot(3),
    run_macro_4: () => runMacroSlot(4),
    run_macro_5: () => runMacroSlot(5),
    run_macro_6: () => runMacroSlot(6),
    run_macro_7: () => runMacroSlot(7),
    run_macro_8: () => runMacroSlot(8),
    run_macro_9: () => runMacroSlot(9),
  };

  useKeyboardShortcuts(keybindings, shortcutHandlers);

  /** Get the icon for a session type */
  const getSessionIcon = (type: string) => {
    switch (type) {
      case "ssh":
        return Globe;
      case "shell":
        return TerminalIcon;
      case "router":
        return ArrowsLeftRight;
      case "modbus":
        return Broadcast;
      case "modbus-server":
        return HardDrives;
      default:
        return PlugsConnected;
    }
  };

  /**
   * The Modbus toolbar button is a "new connection / jump to it" action, not a
   * content-area toggle (gh #191): with a Modbus connection open it selects
   * that session; with none it reveals the connect form.
   */
  const handleModbusButton = useCallback(() => {
    if (isModbusSession) return; // already showing the selected connection
    const existing = sessions.find((s) => isModbusSessionType(s.sessionType));
    if (existing) {
      handleSelectSession(existing.id);
      return;
    }
    setShowModbus(!showModbus);
  }, [isModbusSession, sessions, handleSelectSession, showModbus, setShowModbus]);

  // Responsive sessions pane (gh #202). `sidebarMode` is the user's persisted
  // intent; this is only what gets *rendered*. Deriving it — rather than
  // calling setSidebarMode from a resize handler — is what keeps a narrow
  // window from silently rewriting the saved preference through
  // usePanelVisibility's write-back effect (gh #193). `hidden` is left alone:
  // it is already the most compact state, so overriding it would be fighting an
  // explicit choice.
  const viewportNarrow = useViewportNarrow(SIDEBAR_AUTO_RAIL_BREAKPOINT);

  // Toolbar density (gh #239). Two steps, in the order controls are worth
  // shedding: labels off the toggles first — an icon plus a pressed state still
  // reads — then Send File / Transfer into the overflow, where they keep a full
  // label. Nothing is ever dropped, only moved, which is why the toolbar can
  // stop wrapping at all. Measured on the toolbar rather than the window,
  // because the sessions pane between them is resizable (see layout.ts).
  const { ref: toolbarRef, width: toolbarWidth } = useElementWidth();
  const toolbarCompact = toolbarWidth !== null && toolbarWidth < TOOLBAR_LABELS_MIN_WIDTH;
  const toolbarCondensed = toolbarWidth !== null && toolbarWidth < TOOLBAR_ACTIONS_MIN_WIDTH;
  const effectiveSidebarMode =
    viewportNarrow && sidebarMode === "expanded" ? "rail" : sidebarMode;

  // The tab strip earns its row only once there is something to switch between
  // (gh #203). At zero sessions the welcome screen carries New Connection; at
  // one, the toolbar button below does.
  const showTabStrip = layout === "tabs" && displaySessions.length > 1;

  const hasRightPanels =
    isSerialSession && (showHexView || showDecoder || showActivity);

  return (
    <div className="app">
      {layout === "sidebar" && effectiveSidebarMode !== "hidden" && (
        <Sidebar
          sessions={displaySessions}
          selectedSessionId={selectedSession}
          onSelectSession={handleSelectSession}
          onCloseSession={handleCloseSession}
          onNewConnection={() => setShowDialog(true)}
          onSaveProfile={handleSaveProfile}
          getSessionIcon={getSessionIcon}
          mode={effectiveSidebarMode}
          width={sidebarWidth}
          onResize={setSidebarWidth}
          onResizeCommit={handleSidebarResizeCommit}
          onExpand={handleExpandSidebar}
        />
      )}

      <div className="main-panel">
        {showTabStrip && (
          <TabStrip
            sessions={displaySessions}
            selectedSessionId={selectedSession}
            onSelectSession={handleSelectSession}
            onCloseSession={handleCloseSession}
            onNewConnection={() => setShowDialog(true)}
            onRenameSession={handleRenameSession}
            onSaveProfile={handleSaveProfile}
            getSessionIcon={getSessionIcon}
          />
        )}
        {/* Toolbar: session-type-specific, matching Swift architecture.
            Router has its own toolbar in RouterView. Also shown when the Modbus
            panel is open (even with no sessions) so its toggle stays reachable —
            otherwise opening Modbus from the empty home screen would trap the
            user with no way back. Same reasoning for a hidden sessions pane: the
            List button is the only visible way back, so it must survive closing
            the last session (gh #192). */}
        {(sessions.length > 0 ||
          showModbusPanel ||
          (layout === "sidebar" && sidebarMode === "hidden")) && (
        <div className="toolbar" ref={toolbarRef}>
          {/* Tier 1 — navigation. Icon-only by design: these are the app's own
              chrome, not the session's, and they never carry a label at any
              width. */}
          <div className="toolbar-group">
            {/* Sessions pane cycle (expanded → rail → hidden) — sidebar layout only.
                Tri-state, so it is a button with a state class rather than a
                toggle: `aria-pressed` can only say two things. */}
            {layout === "sidebar" && (
              <button
                className={`toolbar-btn ${
                  effectiveSidebarMode !== "hidden" ? "active" : ""
                }`}
                onClick={handleCycleSidebar}
                title={t("toolbar.cycleSidebar")}
                aria-label={t("toolbar.cycleSidebar")}
                data-testid="sidebar-toggle"
              >
                <List size={14} />
              </button>
            )}

            {/* Tabs layout has no sidebar, so without this the tab strip's own
                "+" would be the only visible way to open a connection — and that
                strip is now hidden at one session (gh #203). */}
            {layout === "tabs" && (
              <button
                className="toolbar-btn"
                onClick={() => setShowDialog(true)}
                title={t("sidebar.newConnection")}
                aria-label={t("sidebar.newConnection")}
                data-testid="toolbar-new-connection"
              >
                <Plus size={14} weight="bold" />
              </button>
            )}

            {/* Settings — always available */}
            <button
              className="toolbar-btn"
              onClick={() => setShowSettings(true)}
              title={t("toolbar.settings")}
              aria-label={t("toolbar.settings")}
              data-testid="settings-open"
            >
              <Gear size={14} />
            </button>

            {/* Modbus — new connection / jump to the open one */}
            <button
              className={`toolbar-btn ${showModbusPanel ? "active" : ""}`}
              onClick={handleModbusButton}
              title={t("toolbar.toggleModbus")}
              aria-label={t("toolbar.toggleModbus")}
              data-testid="modbus-toggle"
            >
              <Broadcast size={14} />
            </button>
          </div>

          {/* Tier 2 — primary actions. Labelled at every width: these are the
              things done mid-session, and an unlabelled icon for "send a break"
              is a guess. Send File and Transfer shed into the overflow below
              TOOLBAR_CONDENSED_WIDTH (see layout.ts). */}
          {(hasTerminal || isRouterSession) && (
            <div className="toolbar-group" data-testid="toolbar-actions">
              {isSerialSession && (
                <button
                  className="toolbar-btn"
                  onClick={handleBreak}
                  disabled={!connected}
                  title={t("toolbar.sendBreak")}
                >
                  <Lightning size={14} />
                  <span>{t("toolbar.break")}</span>
                </button>
              )}

              {hasTerminal && (
                <button
                  className="toolbar-btn"
                  onClick={handleClear}
                  title={t("toolbar.clearTerminal")}
                  data-testid="toolbar-clear"
                >
                  <Eraser size={14} />
                  <span>{t("toolbar.clear")}</span>
                </button>
              )}

              {isSerialSession && !toolbarCondensed && (
                <>
                  <button
                    className="toolbar-btn"
                    onClick={handleSendFile}
                    disabled={!connected || sendingFile}
                    title={t("toolbar.sendFile")}
                    data-testid="send-file-btn"
                  >
                    <FileArrowUp size={14} />
                    <span>{sendingFile ? t("toolbar.sending") : t("toolbar.sendFile")}</span>
                  </button>

                  <button
                    className="toolbar-btn"
                    onClick={() => setShowTransferDialog(true)}
                    disabled={!connected}
                    title={t("toolbar.fileTransfer")}
                    data-testid="transfer-btn"
                  >
                    <ArrowsDownUp size={14} />
                    <span>{t("toolbar.transfer")}</span>
                  </button>
                </>
              )}

              {/* Logging is terminal-generic, not serial-only:
                  `make_reader_callback` feeds `entry.logger` for a PTY session
                  exactly as for a serial one (lib.rs), so gating it on serial
                  denied SSH/Shell a control the backend always supported
                  (gh #236). */}
              {(hasTerminal || isRouterSession) && (
                <button
                  className={`toolbar-btn ${logging ? "active" : ""}`}
                  onClick={handleLogToggle}
                  disabled={!connected}
                  title={logging ? t("toolbar.stopLogging") : t("toolbar.startLogging")}
                  data-testid="log-toggle"
                >
                  <FileText size={14} />
                  <span>{logging ? t("toolbar.stopLog") : t("toolbar.log")}</span>
                </button>
              )}

              {/* Macros is an action, not a setting — it belongs with the things
                  done mid-session rather than in the overflow (gh #239). */}
              {(isSerialSession || isProcessSession) && (
                <div className="macro-toolbar-wrapper">
                  <button
                    ref={macroButtonRef}
                    className={`toolbar-btn ${showMacroList ? "active" : ""}`}
                    onClick={toggleMacroList}
                    disabled={!connected}
                    title={t("toolbar.macros")}
                    aria-haspopup="dialog"
                    aria-expanded={showMacroList}
                    data-testid="macro-toggle"
                  >
                    <Command size={14} />
                    {!toolbarCompact && <span>{t("toolbar.macros")}</span>}
                  </button>
                  <MacroList
                    open={showMacroList}
                    onClose={() => setShowMacroList(false)}
                    onEditMacros={() => setShowMacroEditor(true)}
                    anchorRef={macroButtonRef}
                    refreshSignal={macrosRefresh}
                  />
                </div>
              )}
            </div>
          )}

          {sendFileProgress && (
            <span className="toolbar-progress" data-testid="send-file-progress">
              {t("toolbar.linesProgress", { sent: sendFileProgress.sent, total: sendFileProgress.total })}
            </span>
          )}

          {/* Router actions — same tier, its own group. Emergency stop keeps its
              distinct treatment; it is the one control here you must not hit by
              accident. */}
          {isRouterSession && (
            <div className="toolbar-group" data-testid="toolbar-router-actions">
              <button
                className="toolbar-btn"
                onClick={() => invoke("router_pause").catch(() => {})}
                title={t("toolbar.pauseForwarding")}
              >
                <Pause size={14} />
                <span>{t("toolbar.pause")}</span>
              </button>

              <button
                className="toolbar-btn"
                onClick={() => invoke("router_resume").catch(() => {})}
                title={t("toolbar.resumeForwarding")}
              >
                <Play size={14} />
                <span>{t("toolbar.resume")}</span>
              </button>

              <button
                className="toolbar-btn"
                onClick={() => invoke("router_stop").catch(() => {})}
                title={t("toolbar.stopRouter")}
              >
                <Stop size={14} />
                <span>{t("toolbar.stop")}</span>
              </button>

              <button
                className="toolbar-btn"
                onClick={() => invoke("router_clear").catch(() => {})}
                title={t("toolbar.clearTrafficLog")}
              >
                <Eraser size={14} />
                <span>{t("toolbar.clear")}</span>
              </button>

              <button
                className="toolbar-btn router-emergency-btn"
                onClick={() => invoke("router_emergency_stop").catch(() => {})}
                title={t("toolbar.emergencyStop")}
                aria-label={t("toolbar.emergencyStop")}
              >
                <Warning size={14} weight="fill" />
              </button>
            </div>
          )}

          {/* Tier 3a — device state. `aria-pressed` and a filled pressed style,
              so "on" is legible without relying on hue (gh #239). */}
          {isSerialSession && (
            <div className="toolbar-group" data-testid="toolbar-device-toggles">
              <button
                className="toolbar-toggle"
                aria-pressed={dtr}
                onClick={handleToggleDtr}
                disabled={!connected}
                title={t("toolbar.toggleDtr")}
              >
                DTR
              </button>
              <button
                className="toolbar-toggle"
                aria-pressed={rts}
                onClick={handleToggleRts}
                disabled={!connected}
                title={t("toolbar.toggleRts")}
              >
                RTS
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={localEcho}
                onClick={handleToggleEcho}
                title={t("toolbar.toggleLocalEcho")}
                aria-label={t("toolbar.toggleLocalEcho")}
                data-testid="echo-toggle"
              >
                {localEcho ? <SpeakerHigh size={14} /> : <SpeakerSlash size={14} />}
                {!toolbarCompact && <span>{t("toolbar.echo")}</span>}
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={autoReconnect}
                onClick={handleToggleAutoReconnect}
                title={
                  autoReconnect
                    ? t("toolbar.disableAutoReconnect")
                    : t("toolbar.enableAutoReconnect")
                }
                aria-label={t("toolbar.autoReconnect")}
                data-testid="auto-reconnect-toggle"
                data-enabled={autoReconnect ? "true" : "false"}
              >
                <ArrowsClockwise size={14} weight={autoReconnect ? "bold" : "regular"} />
                {!toolbarCompact && <span>{t("toolbar.autoReconnect")}</span>}
              </button>
            </div>
          )}

          {/* Tier 3b — which panes are showing. Also state, so also toggles. */}
          {isSerialSession && (
            <div className="toolbar-group" data-testid="toolbar-view-toggles">
              <button
                className="toolbar-toggle"
                aria-pressed={showHexView}
                onClick={toggleHexView}
                title={t("toolbar.toggleHexView")}
                aria-label={t("toolbar.toggleHexView")}
                data-testid="hex-view-toggle"
              >
                <HashStraight size={14} />
                {!toolbarCompact && <span>{t("toolbar.hex")}</span>}
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={showDecoder}
                onClick={toggleDecoder}
                title={t("toolbar.toggleDecoderPane")}
                aria-label={t("toolbar.toggleDecoderPane")}
                data-testid="decoder-toggle"
              >
                <Waveform size={14} />
                {!toolbarCompact && <span>{t("toolbar.decoder")}</span>}
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={showActivity}
                onClick={toggleActivity}
                title={t("toolbar.toggleActivityPanel")}
                aria-label={t("toolbar.toggleActivityPanel")}
                data-testid="activity-toggle"
              >
                <ClockCounterClockwise size={14} />
                {!toolbarCompact && <span>{t("toolbar.activity")}</span>}
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={showScript}
                onClick={toggleScript}
                title={t("toolbar.toggleScriptPanel")}
                aria-label={t("toolbar.toggleScriptPanel")}
                data-testid="script-toggle"
              >
                <FileCode size={14} />
                {!toolbarCompact && <span>{t("toolbar.script")}</span>}
              </button>
            </div>
          )}

          {isRouterSession && (
            <div className="toolbar-group" data-testid="toolbar-view-toggles">
              <button
                className="toolbar-toggle"
                aria-pressed={routerShowHex}
                onClick={() => setRouterShowHex(!routerShowHex)}
                title={t("toolbar.toggleHexView")}
                aria-label={t("toolbar.toggleHexView")}
                data-testid="router-hex-toggle"
              >
                <HashStraight size={14} />
                {!toolbarCompact && <span>{t("toolbar.hex")}</span>}
              </button>

              <button
                className="toolbar-toggle"
                aria-pressed={routerShowDecoder}
                onClick={() => setRouterShowDecoder(!routerShowDecoder)}
                title={t("toolbar.toggleDecoder")}
                aria-label={t("toolbar.toggleDecoder")}
                data-testid="router-decoder-toggle"
              >
                <Waveform size={14} />
                {!toolbarCompact && <span>{t("toolbar.decoder")}</span>}
              </button>
            </div>
          )}

          {/* Tier 4 — the overflow. Settings-shaped controls that were occupying
              primary real estate (font size, line ending, log format), plus
              whatever the current width has shed. Everything in here keeps a
              real label and stays keyboard-reachable (gh #239). */}
          {(hasTerminal || isRouterSession) && (
            <ToolbarOverflow>
              {hasTerminal && (
                <ToolbarOverflowRow label={t("toolbar.fontSize")}>
                  <button
                    className="toolbar-btn"
                    onClick={() => handleFontSizeChange(-1)}
                    title={t("toolbar.decreaseFontSize")}
                    aria-label={t("toolbar.decreaseFontSize")}
                    data-testid="font-size-decrease"
                  >
                    <MagnifyingGlassMinus size={14} />
                  </button>
                  <span className="toolbar-font-size" data-testid="font-size-label">
                    {fontSize}px
                  </span>
                  <button
                    className="toolbar-btn"
                    onClick={() => handleFontSizeChange(1)}
                    title={t("toolbar.increaseFontSize")}
                    aria-label={t("toolbar.increaseFontSize")}
                    data-testid="font-size-increase"
                  >
                    <MagnifyingGlassPlus size={14} />
                  </button>
                </ToolbarOverflowRow>
              )}

              {isSerialSession && (
                <ToolbarOverflowRow label={t("lineEnding.mode")} htmlFor="toolbar-line-ending">
                  <select
                    id="toolbar-line-ending"
                    className="toolbar-select"
                    value={lineEnding}
                    onChange={(e) => handleLineEndingChange(e.target.value)}
                    title={t("lineEnding.mode")}
                    data-testid="line-ending-select"
                  >
                    <option value="raw">{t("lineEnding.raw")}</option>
                    <option value="cr_to_crlf">{t("lineEnding.crToCrlf")}</option>
                    <option value="cr_to_lf">{t("lineEnding.crToLf")}</option>
                    <option value="lf_to_crlf">{t("lineEnding.lfToCrlf")}</option>
                  </select>
                </ToolbarOverflowRow>
              )}

              {(hasTerminal || isRouterSession) && (
                <ToolbarOverflowRow label={t("toolbar.logFormat")} htmlFor="toolbar-log-format">
                  <select
                    id="toolbar-log-format"
                    className="toolbar-select"
                    value={logTimestamped ? "timestamped" : "raw"}
                    onChange={(e) => setLogTimestamped(e.target.value === "timestamped")}
                    disabled={logging}
                    title={t("toolbar.logFormat")}
                    data-testid="log-format-select"
                  >
                    <option value="raw">{t("toolbar.raw")}</option>
                    <option value="timestamped">{t("toolbar.timestamped")}</option>
                  </select>
                </ToolbarOverflowRow>
              )}

              {/* Shed from tier 2 at this width — moved, not removed. */}
              {isSerialSession && toolbarCondensed && (
                <>
                  <button
                    className="toolbar-btn"
                    onClick={handleSendFile}
                    disabled={!connected || sendingFile}
                    title={t("toolbar.sendFile")}
                    data-testid="send-file-btn"
                  >
                    <FileArrowUp size={14} />
                    <span>{sendingFile ? t("toolbar.sending") : t("toolbar.sendFile")}</span>
                  </button>
                  <button
                    className="toolbar-btn"
                    onClick={() => setShowTransferDialog(true)}
                    disabled={!connected}
                    title={t("toolbar.fileTransfer")}
                    data-testid="transfer-btn"
                  >
                    <ArrowsDownUp size={14} />
                    <span>{t("toolbar.transfer")}</span>
                  </button>
                </>
              )}
            </ToolbarOverflow>
          )}
        </div>
        )}

        {/* Settings shows the error itself while it is open. */}
        {settingsSaveError !== null && !showSettings && (
          <div role="alert">
            <AlertBanner
              message={t("settings.saveFailed", { error: settingsSaveError })}
              severity="error"
              onDismiss={dismissSettingsSaveError}
            />
          </div>
        )}

        <div className="content-area">
          {sessions.length === 0 && !showModbusPanel && (
            <HomeLauncher
              recents={recents}
              settings={appSettings}
              onConnect={handleConnect}
              onNewConnection={() => setShowDialog(true)}
              onOpenModbus={() => setShowModbus(true)}
              onOpenSettings={() => setShowSettings(true)}
              onManageProfiles={() => setProfileManager({})}
              profilesRevision={profilesRevision}
            />
          )}
          {/* Router session: show RouterView as main content */}
          {isRouterSession && !showModbusPanel && <RouterView visible={true} showHex={routerShowHex} showDecoder={routerShowDecoder} />}
          {/* Modbus session selected (or the standalone connect form) */}
          {showModbusPanel && (
            <ModbusClientPanel
              visible={true}
              selectedId={isModbusSession ? selectedSession : null}
              selectedKind={
                isModbusSession
                  ? sessionType === "modbus-server"
                    ? "server"
                    : "client"
                  : null
              }
              newConnection={showModbus && !isModbusSession}
              refreshSignal={modbusRefresh}
              onSessionsChanged={refreshModbusSessions}
            />
          )}
          {/* A session another process owns: status only, no controls (gh #186) */}
          {isExternalSelected && selectedSessionRow && !showModbusPanel && (
            <ExternalSessionPane session={selectedSessionRow} />
          )}
          {/* Terminal sessions: show terminal + panels */}
          {/* Vertical split: the terminal area above, the script panel below.
              Always mounted for the same reason as the horizontal one — the
              terminal div's position in the tree must never change (gh #238) —
              so `collapsed` hides the divider and the lower pane instead of
              unmounting the whole thing. Scoped to these two rather than to all
              of `.content-area`, because the welcome, Router and Modbus screens
              never show a script panel and have no business inside a splitter. */}
          {/* The host div carries the visibility, not the splitter: the splitter
              must stay mounted (see below) but must not occupy the content
              column when there is no terminal, or the welcome screen re-centres
              around it — which it did, shifting ~219px. */}
          <div
            className="terminal-split-host"
            style={{ display: !hasTerminal || showModbusPanel ? "none" : "flex" }}
          >
          <ResizableSplitter
            direction="vertical"
            minFirstPane={120}
            minSecondPane={100}
            collapsed={!showScript}
            // The script panel is the sized pane: a user drags "how tall is the
            // script panel", and it must keep that height when the window
            // resizes — which is how it behaved before (gh #238).
            sizedPane="second"
            firstPaneSize={scriptPanelHeight ?? SCRIPT_PANEL_DEFAULT_HEIGHT}
            onResize={setScriptPanelHeight}
            label={t("app.dragToResizeScriptPanel")}
            handleTestId="script-panel-splitter"
          >
          <div className="terminal-and-panels">
            {/* One splitter, always mounted (gh #238).

                It stays mounted even with no panels open — `collapsed` hides the
                divider and the second pane — because the terminal div must never
                change position in the React tree: `term.open(termRef.current)`
                runs in an effect with `[]` deps, so a remount would leave xterm
                bound to a detached node and the terminal permanently blank, with
                no error. `App.test.tsx` pins that. */}
            <ResizableSplitter
              direction="horizontal"
              minFirstPane={200}
              minSecondPane={PANE_MIN_WIDTH}
              collapsed={!hasRightPanels}
              firstPaneSize={terminalPaneWidth}
              onResize={setTerminalPaneWidth}
              label={t("app.terminalAndPanelsSplitter")}
              handleTestId="content-splitter"
            >
              <div
                className={`terminal-container ${
                  selectedSession && drivenSessions[selectedSession] ? "driven" : ""
                }`}
                data-testid="terminal-container"
                ref={termRef}
                style={{ flex: 1, minWidth: 200 }}
              />
                <div className="right-panels">
                  {/* The hex+decoder pair keeps its draggable splitter — that
                      is the arrangement every visual baseline captures, and the
                      one users have. A third pane (gh #230) makes the splitter
                      combinatorics messy for little gain, so once Activity
                      joins, the panes share the row evenly instead. */}
                  {showHexView && showDecoder && !showActivity ? (
                    <ResizableSplitter
                      direction="horizontal"
                      minFirstPane={PANE_MIN_WIDTH}
                      minSecondPane={PANE_MIN_WIDTH}
                      label={t("app.hexAndDecoderSplitter")}
                    >
                      <HexView visible={true} key={selectedSession ?? "none"} />
                      <DecoderPane key={selectedSession ?? "none"} />
                    </ResizableSplitter>
                  ) : (
                    <>
                      {showHexView && <HexView visible={true} key={selectedSession ?? "none"} />}
                      {showDecoder && <DecoderPane key={selectedSession ?? "none"} />}
                      {showActivity && (
                        <ActivityPanel
                          key={selectedSession ?? "none"}
                          sessionId={selectedSession}
                          onClose={toggleActivity}
                        />
                      )}
                    </>
                  )}
                </div>
            </ResizableSplitter>
          </div>
            <div
              className="script-panel-wrap"
              data-testid="script-panel-wrap"
            >
              <ScriptPanel />
            </div>
          </ResizableSplitter>
          </div>
        </div>

        {/* The status bar reports the selected session's state — so it needs a
            selected session. Without `hasSession` the empty home screen showed a
            full-width accent band reading "Disconnected / TX: 0 / RX: 0" with
            live CTS/DSR/DCD indicators, describing a serial port that does not
            exist (gh #234). The bar is also meaningless while the Modbus panel
            owns the content area (gh #191), and wrong for a session another
            process owns, whose counters live in its own pane (gh #186).

            SSH and Shell sessions keep it: `StatusBar` already renders a form
            for them rather than port/baud. */}
        {hasSession && !showModbusPanel && !isExternalSelected && (
          <StatusBar
            sessionId={selectedSession}
            connected={connected}
            portName={portName}
            baudRate={baudRate}
            txBytes={txBytes}
            rxBytes={rxBytes}
            displayDroppedBytes={displayDropped}
            sessionType={sessionType}
            driven={
              selectedSession ? Boolean(drivenSessions[selectedSession]) : false
            }
            reconnectAttempt={reconnectAttempt}
          />
        )}
      </div>

      <TransferProgress />

      <TransferDialog
        open={showTransferDialog}
        onClose={() => setShowTransferDialog(false)}
      />

      <ConnectionDialog
        open={showDialog}
        onClose={() => setShowDialog(false)}
        onConnect={handleConnect}
        onOpenModbus={() => setShowModbus(true)}
      />

      <ProfileManager
        open={profileManager !== null}
        onClose={closeProfileManager}
        onConnect={handleProfileConnect}
        startSaving={Boolean(profileManager?.draft)}
        currentSettings={profileManager?.draft}
      />

      <MacroEditor
        open={showMacroEditor}
        onClose={() => setShowMacroEditor(false)}
        onMacrosChanged={() => setMacrosRefresh((n) => n + 1)}
      />

      <SettingsPanel
        open={showSettings}
        onClose={() => setShowSettings(false)}
        onSettingsChanged={handleSettingsChanged}
      />
    </div>
  );
}

export default App;
