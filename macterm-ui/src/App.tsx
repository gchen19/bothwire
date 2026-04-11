import { useState, useEffect, useRef, useCallback } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "@xterm/xterm/css/xterm.css";

function App() {
  const termRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);

  const [ports, setPorts] = useState<any[]>([]);
  const [selectedPort, setSelectedPort] = useState("");
  const [baudRate, setBaudRate] = useState("115200");
  const [connected, setConnected] = useState(false);
  const [status, setStatus] = useState("Disconnected");
  const [txBytes, setTxBytes] = useState(0);
  const [rxBytes, setRxBytes] = useState(0);

  // Initialize terminal
  useEffect(() => {
    if (!termRef.current) return;

    const term = new Terminal({
      cursorBlink: true,
      fontFamily: "'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace",
      fontSize: 14,
      theme: {
        background: "#1e1e1e",
        foreground: "#d4d4d4",
        cursor: "#d4d4d4",
        selectionBackground: "#264f78",
      },
    });

    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(termRef.current);
    fitAddon.fit();

    terminalRef.current = term;
    fitAddonRef.current = fitAddon;

    // Handle resize
    const resizeObserver = new ResizeObserver(() => fitAddon.fit());
    resizeObserver.observe(termRef.current);

    // Handle keyboard input -> send to serial
    term.onData((data) => {
      if (connected) {
        invoke("send_data", { data }).catch(console.error);
      }
    });

    term.writeln("\x1b[1;36mMacTerm\x1b[0m — Serial Terminal for Linux");
    term.writeln("Select a port and click Connect.\r\n");

    return () => {
      resizeObserver.disconnect();
      term.dispose();
    };
  }, []);

  // Listen for serial data from backend
  useEffect(() => {
    const unlisten = listen<string>("serial-rx", (event) => {
      terminalRef.current?.write(event.payload);
    });

    const unlistenStatus = listen<any>("session-status", (event) => {
      const s = event.payload;
      setConnected(s.connected);
      setTxBytes(s.bytes_sent || 0);
      setRxBytes(s.bytes_received || 0);
      setStatus(s.connected ? "Connected" : "Disconnected");
    });

    return () => {
      unlisten.then((f) => f());
      unlistenStatus.then((f) => f());
    };
  }, []);

  // Refresh ports
  const refreshPorts = useCallback(async () => {
    try {
      const result = await invoke<any[]>("list_ports");
      setPorts(result);
      if (result.length > 0 && !selectedPort) {
        setSelectedPort(result[0].path);
      }
    } catch (e) {
      console.error("Failed to list ports:", e);
    }
  }, [selectedPort]);

  useEffect(() => {
    refreshPorts();
  }, []);

  const handleConnect = async () => {
    if (connected) {
      await invoke("disconnect");
      setConnected(false);
      setStatus("Disconnected");
      terminalRef.current?.writeln("\r\n\x1b[33mDisconnected.\x1b[0m\r\n");
    } else {
      try {
        setStatus("Connecting...");
        terminalRef.current?.writeln(
          `\r\n\x1b[33mConnecting to ${selectedPort} at ${baudRate}...\x1b[0m`
        );
        await invoke("connect", {
          port: selectedPort,
          baud: parseInt(baudRate),
        });
        setConnected(true);
        setStatus("Connected");
        terminalRef.current?.writeln("\x1b[32mConnected!\x1b[0m\r\n");
      } catch (e: any) {
        setStatus("Error");
        terminalRef.current?.writeln(`\x1b[31mError: ${e}\x1b[0m\r\n`);
      }
    }
  };

  return (
    <div className="app">
      <div className="toolbar">
        <select
          value={selectedPort}
          onChange={(e) => setSelectedPort(e.target.value)}
          disabled={connected}
        >
          <option value="">Select port...</option>
          {ports.map((p) => (
            <option key={p.path} value={p.path}>
              {p.description ? `${p.path} — ${p.description}` : p.path}
            </option>
          ))}
        </select>

        <input
          type="text"
          value={baudRate}
          onChange={(e) => setBaudRate(e.target.value)}
          disabled={connected}
          placeholder="Baud"
        />

        <button onClick={refreshPorts} disabled={connected}>
          Refresh
        </button>

        <button
          onClick={handleConnect}
          className={connected ? "danger" : "connected"}
        >
          {connected ? "Disconnect" : "Connect"}
        </button>

        <div className="spacer" />

        <span className={`status ${connected ? "connected" : ""}`}>
          {status}
          {connected && ` | TX: ${txBytes} RX: ${rxBytes}`}
        </span>
      </div>

      <div className="terminal-container" ref={termRef} />
    </div>
  );
}

export default App;
