import { useState, useEffect, useRef, useCallback } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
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
} from "@phosphor-icons/react";
import "@xterm/xterm/css/xterm.css";

import Sidebar, { SessionInfo } from "./components/Sidebar";
import StatusBar from "./components/StatusBar";
import ConnectionDialog, {
  ConnectionConfig,
} from "./components/ConnectionDialog";
import HexView from "./components/HexView";
import DecoderPane from "./components/DecoderPane";
import ScriptPanel from "./components/ScriptPanel";
import MacroList from "./components/MacroList";
import MacroEditor from "./components/MacroEditor";
import RouterView from "./components/RouterView";
import ResizableSplitter from "./components/ResizableSplitter";

function App() {
  const termRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const localEchoRef = useRef(false);

  const [connected, setConnected] = useState(false);
  const [txBytes, setTxBytes] = useState(0);
  const [rxBytes, setRxBytes] = useState(0);
  const [portName, setPortName] = useState("");
  const [baudRate, setBaudRate] = useState(115200);
  const [sessionType, setSessionType] = useState<string>("serial");
  const [dtr, setDtr] = useState(true);
  const [rts, setRts] = useState(true);
  const [lineEnding, setLineEnding] = useState("cr_to_crlf");

  const [localEcho, setLocalEcho] = useState(false);
  const [fontSize, setFontSize] = useState(14);
  const [sendingFile, setSendingFile] = useState(false);
  const [sendFileProgress, setSendFileProgress] = useState<{
    sent: number;
    total: number;
  } | null>(null);

  const [logging, setLogging] = useState(false);
  const [logTimestamped, setLogTimestamped] = useState(false);

  const [showDialog, setShowDialog] = useState(false);
  const [showSidebar, setShowSidebar] = useState(true);
  const [showHexView, setShowHexView] = useState(false);
  const [showDecoder, setShowDecoder] = useState(false);
  const [showScript, setShowScript] = useState(false);
  const [showMacroList, setShowMacroList] = useState(false);
  const [showMacroEditor, setShowMacroEditor] = useState(false);
  const [showRouter, setShowRouter] = useState(false);
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [selectedSession, setSelectedSession] = useState<string | null>(null);
  const macroButtonRef = useRef<HTMLButtonElement>(null);
  const selectedSessionRef = useRef<string | null>(null);

  // Keep ref in sync
  useEffect(() => {
    selectedSessionRef.current = selectedSession;
  }, [selectedSession]);

  // Determine if the current session is serial (for serial-only toolbar buttons)
  const isSerialSession = sessionType === "serial";
  const isRouterSession = sessions.find(s => s.id === selectedSession)?.sessionType === "router";

  // Initialize terminal
  useEffect(() => {
    if (!termRef.current) return;

    const term = new Terminal({
      cursorBlink: true,
      fontFamily: "'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace",
      fontSize: 14,
      scrollback: 10000,
      theme: {
        background: "#1e1e1e",
        foreground: "#f0f0f0",
        cursor: "#f0f0f0",
        selectionBackground: "#264f78",
      },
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
      // Local echo: write typed data to terminal before sending
      if (localEchoRef.current) {
        term.write(data);
      }
      invoke("send_data", { data }).catch(() => {});
    });

    // Terminal title from OSC escape sequences
    term.onTitleChange((title) => {
      if (title) {
        document.title = `MacTerm \u2014 ${title}`;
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

    term.writeln("\x1b[1;36mMacTerm\x1b[0m \u2014 Terminal\r\n");

    return () => {
      resizeObserver.disconnect();
      term.dispose();
    };
  }, []);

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

      // Update the specific session in our sessions list
      setSessions((prev) =>
        prev.map((sess) =>
          sess.id === statusSessionId
            ? { ...sess, connected: s.connected }
            : sess
        )
      );

      // Only update global status indicators for the selected session
      if (statusSessionId === selectedSession) {
        setConnected(s.connected);
        setTxBytes(s.bytes_sent || 0);
        setRxBytes(s.bytes_received || 0);
      }
    });

    return () => {
      unlisten.then((f) => f());
      unlistenProgress.then((f) => f());
      unlistenStatus.then((f) => f());
    };
  }, [selectedSession]);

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
          setSessions((prev) => [...prev, newSession]);
          setSelectedSession(routerSessionId);
          setShowRouter(true);
          setShowDialog(false);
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
        }

        // Clear terminal for fresh session
        terminalRef.current?.reset();

        setSessions((prev) => [...prev, newSession]);
        setSelectedSession(sessionId);
        setConnected(true);
        setPortName(newSession.portName);
        setBaudRate(newSession.baudRate);
        setSessionType(newSession.sessionType || "serial");
        setTxBytes(0);
        setRxBytes(0);
        setDtr(true);
        setRts(true);
        setShowDialog(false);

        // Send initial resize for PTY sessions
        if (config.type !== "serial" && terminalRef.current) {
          const cols = terminalRef.current.cols;
          const rows = terminalRef.current.rows;
          invoke("resize_terminal", { cols, rows, sessionId }).catch(() => {});
        }
      } catch (e: any) {
        alert(`Connection failed: ${e}`);
      }
    },
    []
  );

  const handleSelectSession = useCallback(
    async (id: string) => {
      setSelectedSession(id);
      try {
        await invoke("select_session", { sessionId: id });
      } catch {
        // Ignore selection errors
      }

      // Update status bar for the newly selected session
      const session = sessions.find((s) => s.id === id);
      if (session) {
        setConnected(session.connected);
        setPortName(session.portName);
        setBaudRate(session.baudRate);
        setSessionType(session.sessionType || "serial");
      }
    },
    [sessions]
  );

  const handleCloseSession = useCallback(
    async (id: string) => {
      try {
        // Router sessions need router_stop, not close_session
        const session = sessions.find((s) => s.id === id);
        if (session?.sessionType === "router") {
          await invoke("router_stop");
        } else {
          await invoke("close_session", { sessionId: id });
        }
      } catch {
        // Ignore
      }
      // Clear router state if closing a router session
      const closingSession = sessions.find((s) => s.id === id);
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
        "\r\n\x1b[33mSession closed.\x1b[0m\r\n"
      );
    },
    [selectedSession]
  );

  const handleToggleDtr = async () => {
    const newVal = !dtr;
    try {
      await invoke("set_dtr", { level: newVal });
      setDtr(newVal);
    } catch (e) {
      console.error("Failed to set DTR:", e);
    }
  };

  const handleToggleRts = async () => {
    const newVal = !rts;
    try {
      await invoke("set_rts", { level: newVal });
      setRts(newVal);
    } catch (e) {
      console.error("Failed to set RTS:", e);
    }
  };

  const handleBreak = async () => {
    try {
      await invoke("send_break");
    } catch (e) {
      console.error("Failed to send break:", e);
    }
  };

  const handleClear = () => {
    terminalRef.current?.clear();
  };

  const handleLineEndingChange = async (mode: string) => {
    try {
      await invoke("set_line_ending", { mode });
      setLineEnding(mode);
    } catch (e) {
      console.error("Failed to set line ending:", e);
    }
  };

  const handleToggleEcho = async () => {
    const newVal = !localEcho;
    try {
      await invoke("set_local_echo", { enabled: newVal });
      setLocalEcho(newVal);
      localEchoRef.current = newVal;
    } catch (e) {
      console.error("Failed to set local echo:", e);
    }
  };

  const handleSendFile = async () => {
    try {
      // Use Tauri dialog to pick a file
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({
        multiple: false,
        title: "Select file to send",
      });
      if (!selected) return;

      const filePath = typeof selected === "string" ? selected : selected.path;
      if (!filePath) return;

      setSendingFile(true);
      setSendFileProgress(null);

      terminalRef.current?.writeln(
        `\r\n\x1b[33mSending file: ${filePath}\x1b[0m`
      );

      const bytesSent = await invoke<number>("send_file", {
        path: filePath,
        delayMs: 50,
      });

      terminalRef.current?.writeln(
        `\r\n\x1b[32mFile sent (${bytesSent} bytes)\x1b[0m\r\n`
      );
    } catch (e: any) {
      terminalRef.current?.writeln(`\r\n\x1b[31mSend file error: ${e}\x1b[0m\r\n`);
    } finally {
      setSendingFile(false);
      setSendFileProgress(null);
    }
  };

  const handleLogToggle = async () => {
    if (logging) {
      try {
        await invoke("log_stop");
        setLogging(false);
        terminalRef.current?.writeln("\r\n\x1b[33mLogging stopped.\x1b[0m");
      } catch (e) {
        console.error("Failed to stop logging:", e);
      }
    } else {
      try {
        const { save } = await import("@tauri-apps/plugin-dialog");
        const selected = await save({
          title: "Save session log",
          defaultPath: "session.log",
          filters: [{ name: "Log files", extensions: ["log", "txt"] }],
        });
        if (!selected) return;

        await invoke("log_start", {
          path: selected,
          timestamped: logTimestamped,
        });
        setLogging(true);
        terminalRef.current?.writeln(
          `\r\n\x1b[33mLogging to: ${selected} (${logTimestamped ? "timestamped" : "raw"})\x1b[0m`
        );
      } catch (e: any) {
        terminalRef.current?.writeln(
          `\r\n\x1b[31mLog error: ${e}\x1b[0m`
        );
      }
    }
  };

  const handleFontSizeChange = (delta: number) => {
    const newSize = Math.max(6, Math.min(72, fontSize + delta));
    setFontSize(newSize);
    if (terminalRef.current) {
      terminalRef.current.options.fontSize = newSize;
      fitAddonRef.current?.fit();
    }
    invoke("set_font_size", { size: newSize }).catch(() => {});
  };

  /** Get the icon for a session type */
  const getSessionIcon = (type: string) => {
    switch (type) {
      case "ssh":
        return Globe;
      case "shell":
        return TerminalIcon;
      case "router":
        return ArrowsLeftRight;
      default:
        return PlugsConnected;
    }
  };

  const hasRightPanels = showHexView || showDecoder;

  return (
    <div className="app">
      {showSidebar && (
        <Sidebar
          sessions={sessions}
          selectedSessionId={selectedSession}
          onSelectSession={handleSelectSession}
          onCloseSession={handleCloseSession}
          onNewConnection={() => setShowDialog(true)}
          getSessionIcon={getSessionIcon}
        />
      )}

      <div className="main-panel">
        <div className="toolbar">
          <button
            className={`toolbar-btn ${showSidebar ? "active" : ""}`}
            onClick={() => setShowSidebar(!showSidebar)}
            title="Toggle Sidebar"
          >
            <List size={14} />
          </button>

          <div className="toolbar-separator" />
          <button
            className={`toolbar-btn ${dtr ? "active" : ""}`}
            onClick={handleToggleDtr}
            disabled={!connected || !isSerialSession}
            title="Toggle DTR"
          >
            DTR
          </button>
          <button
            className={`toolbar-btn ${rts ? "active" : ""}`}
            onClick={handleToggleRts}
            disabled={!connected || !isSerialSession}
            title="Toggle RTS"
          >
            RTS
          </button>

          <div className="toolbar-separator" />

          <button
            className="toolbar-btn"
            onClick={handleBreak}
            disabled={!connected || !isSerialSession}
            title="Send Break"
          >
            <Lightning size={14} />
            <span>Break</span>
          </button>

          <button
            className="toolbar-btn"
            onClick={handleClear}
            title="Clear Terminal"
          >
            <Eraser size={14} />
            <span>Clear</span>
          </button>

          <div className="toolbar-separator" />

          <button
            className={`toolbar-btn ${localEcho ? "active" : ""}`}
            onClick={handleToggleEcho}
            title="Toggle Local Echo"
            data-testid="echo-toggle"
          >
            {localEcho ? <SpeakerHigh size={14} /> : <SpeakerSlash size={14} />}
            <span>Echo</span>
          </button>

          <button
            className="toolbar-btn"
            onClick={handleSendFile}
            disabled={!connected || sendingFile}
            title="Send File"
            data-testid="send-file-btn"
          >
            <FileArrowUp size={14} />
            <span>{sendingFile ? "Sending..." : "Send File"}</span>
          </button>

          {sendFileProgress && (
            <span className="toolbar-progress" data-testid="send-file-progress">
              {sendFileProgress.sent}/{sendFileProgress.total} lines
            </span>
          )}

          <div className="toolbar-separator" />

          <button
            className={`toolbar-btn ${logging ? "active" : ""}`}
            onClick={handleLogToggle}
            disabled={!connected}
            title={logging ? "Stop Logging" : "Start Logging"}
            data-testid="log-toggle"
          >
            <FileText size={14} />
            <span>{logging ? "Stop Log" : "Log"}</span>
          </button>

          <select
            className="toolbar-select"
            value={logTimestamped ? "timestamped" : "raw"}
            onChange={(e) => setLogTimestamped(e.target.value === "timestamped")}
            disabled={logging}
            title="Log format"
            data-testid="log-format-select"
          >
            <option value="raw">Raw</option>
            <option value="timestamped">Timestamped</option>
          </select>

          <div className="toolbar-separator" />

          <button
            className="toolbar-btn"
            onClick={() => handleFontSizeChange(-1)}
            title="Decrease Font Size"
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
            title="Increase Font Size"
            data-testid="font-size-increase"
          >
            <MagnifyingGlassPlus size={14} />
          </button>

          <div className="toolbar-separator" />

          <button
            className={`toolbar-btn ${showHexView ? "active" : ""}`}
            onClick={() => setShowHexView(!showHexView)}
            title="Toggle Hex View"
            data-testid="hex-view-toggle"
          >
            <HashStraight size={14} />
            <span>Hex</span>
          </button>

          <button
            className={`toolbar-btn ${showDecoder ? "active" : ""}`}
            onClick={() => setShowDecoder(!showDecoder)}
            title="Toggle Decoder Pane"
            data-testid="decoder-toggle"
          >
            <Waveform size={14} />
            <span>Decoder</span>
          </button>

          <button
            className={`toolbar-btn ${showScript ? "active" : ""}`}
            onClick={() => setShowScript(!showScript)}
            title="Toggle Script Panel"
            data-testid="script-toggle"
          >
            <FileCode size={14} />
            <span>Script</span>
          </button>

          <div className="toolbar-separator" />

          <div className="macro-toolbar-wrapper">
            <button
              ref={macroButtonRef}
              className={`toolbar-btn ${showMacroList ? "active" : ""}`}
              onClick={() => setShowMacroList(!showMacroList)}
              disabled={!connected}
              title="Macros"
              data-testid="macro-toggle"
            >
              <Command size={14} />
              <span>Macros</span>
            </button>
            <MacroList
              open={showMacroList}
              onClose={() => setShowMacroList(false)}
              onEditMacros={() => setShowMacroEditor(true)}
              anchorRef={macroButtonRef}
            />
          </div>

          <div className="toolbar-separator" />

          <select
            className="toolbar-select"
            value={lineEnding}
            onChange={(e) => handleLineEndingChange(e.target.value)}
            title="Line ending mode"
          >
            <option value="raw">Raw (no translation)</option>
            <option value="cr_to_crlf">CR &rarr; CRLF</option>
            <option value="cr_to_lf">CR &rarr; LF</option>
            <option value="lf_to_crlf">LF &rarr; CRLF</option>
          </select>
        </div>

        <div className="content-area">
          {sessions.length === 0 && (
            <div className="welcome-screen">
              <div className="welcome-content">
                <h1>MacTerm</h1>
                <p>Terminal</p>
                <button className="welcome-connect-btn" onClick={() => setShowDialog(true)}>
                  <PlugsConnected size={20} />
                  New Connection
                </button>
              </div>
            </div>
          )}
          {/* Router session: show RouterView as main content */}
          {isRouterSession && <RouterView visible={true} />}
          {/* Terminal sessions: show terminal + panels */}
          <div className="terminal-and-panels" style={{ display: (sessions.length === 0 || isRouterSession) ? 'none' : 'flex' }}>
            <div className="terminal-container" ref={termRef} style={hasRightPanels ? { flex: '1 1 0%', minWidth: 200 } : { flex: 1 }} />
            {hasRightPanels && (
              <div className="splitter-and-panels" style={{ display: 'flex', flexDirection: 'row', flex: '0 0 auto', width: '50%', minWidth: 200 }}>
                <div className="panel-splitter" style={{ width: 4, cursor: 'col-resize', background: '#404040', flexShrink: 0 }}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    const panels = e.currentTarget.parentElement!;
                    const container = panels.parentElement!;
                    const onMove = (ev: MouseEvent) => {
                      const rect = container.getBoundingClientRect();
                      const panelWidth = rect.right - ev.clientX;
                      const clamped = Math.max(200, Math.min(panelWidth, rect.width - 200));
                      panels.style.width = clamped + 'px';
                    };
                    const onUp = () => {
                      document.removeEventListener('mousemove', onMove);
                      document.removeEventListener('mouseup', onUp);
                      e.currentTarget.style.background = '#404040';
                    };
                    e.currentTarget.style.background = '#007acc';
                    document.addEventListener('mousemove', onMove);
                    document.addEventListener('mouseup', onUp);
                  }}
                  onMouseEnter={(e) => { (e.currentTarget as HTMLElement).style.background = '#007acc'; }}
                  onMouseLeave={(e) => { (e.currentTarget as HTMLElement).style.background = '#404040'; }}
                />
                <div className="right-panels">
                  {showHexView && showDecoder ? (
                    <ResizableSplitter direction="horizontal" minFirstPane={150} minSecondPane={150}>
                      <HexView visible={true} />
                      <DecoderPane />
                    </ResizableSplitter>
                  ) : (
                    <>
                      {showHexView && <HexView visible={true} />}
                      {showDecoder && <DecoderPane />}
                    </>
                  )}
                </div>
              </div>
            )}
          </div>
          {showScript && <ScriptPanel />}
        </div>

        <StatusBar
          connected={connected}
          portName={portName}
          baudRate={baudRate}
          txBytes={txBytes}
          rxBytes={rxBytes}
          sessionType={sessionType}
        />
      </div>

      <ConnectionDialog
        open={showDialog}
        onClose={() => setShowDialog(false)}
        onConnect={handleConnect}
      />

      <MacroEditor
        open={showMacroEditor}
        onClose={() => setShowMacroEditor(false)}
        onMacrosChanged={() => {}}
      />
    </div>
  );
}

export default App;
