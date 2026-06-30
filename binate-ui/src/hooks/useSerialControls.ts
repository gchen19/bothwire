import { useState, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import i18n from "../i18n";

export interface SerialControlsState {
  dtr: boolean;
  rts: boolean;
  lineEnding: string;
  localEcho: boolean;
  fontSize: number;
  sendingFile: boolean;
  sendFileProgress: { sent: number; total: number } | null;
  logging: boolean;
  logTimestamped: boolean;
}

export interface SerialControlsActions {
  handleToggleDtr: () => Promise<void>;
  handleToggleRts: () => Promise<void>;
  handleBreak: () => Promise<void>;
  handleLineEndingChange: (mode: string) => Promise<void>;
  handleToggleEcho: () => Promise<void>;
  handleFontSizeChange: (delta: number) => void;
  handleSendFile: () => Promise<void>;
  handleLogToggle: () => Promise<void>;
  setSendFileProgress: (v: { sent: number; total: number } | null) => void;
  setDtr: React.Dispatch<React.SetStateAction<boolean>>;
  setRts: React.Dispatch<React.SetStateAction<boolean>>;
  setLogTimestamped: React.Dispatch<React.SetStateAction<boolean>>;
  localEchoRef: React.MutableRefObject<boolean>;
}

export default function useSerialControls(
  terminalRef: React.MutableRefObject<Terminal | null>
): SerialControlsState & SerialControlsActions {
  const [dtr, setDtr] = useState(true);
  const [rts, setRts] = useState(true);
  const [lineEnding, setLineEnding] = useState("cr_to_crlf");
  const [localEcho, setLocalEcho] = useState(false);
  const [fontSize, setFontSize] = useState(14);
  const [sendingFile, setSendingFile] = useState(false);
  const [sendFileProgress, setSendFileProgress] = useState<{ sent: number; total: number } | null>(null);
  const [logging, setLogging] = useState(false);
  const [logTimestamped, setLogTimestamped] = useState(false);
  const localEchoRef = useRef(false);

  const handleToggleDtr = useCallback(async () => {
    const newVal = !dtr;
    try {
      await invoke("set_dtr", { level: newVal });
      setDtr(newVal);
    } catch (e) {
      console.error("Failed to set DTR:", e);
    }
  }, [dtr]);

  const handleToggleRts = useCallback(async () => {
    const newVal = !rts;
    try {
      await invoke("set_rts", { level: newVal });
      setRts(newVal);
    } catch (e) {
      console.error("Failed to set RTS:", e);
    }
  }, [rts]);

  const handleBreak = useCallback(async () => {
    try {
      await invoke("send_break");
    } catch (e) {
      console.error("Failed to send break:", e);
    }
  }, []);

  const handleLineEndingChange = useCallback(async (mode: string) => {
    try {
      await invoke("set_line_ending", { mode });
      setLineEnding(mode);
    } catch (e) {
      console.error("Failed to set line ending:", e);
    }
  }, []);

  const handleToggleEcho = useCallback(async () => {
    const newVal = !localEcho;
    try {
      await invoke("set_local_echo", { enabled: newVal });
      setLocalEcho(newVal);
      localEchoRef.current = newVal;
    } catch (e) {
      console.error("Failed to set local echo:", e);
    }
  }, [localEcho]);

  const handleFontSizeChange = useCallback((delta: number) => {
    setFontSize((prev) => {
      const next = Math.max(8, Math.min(32, prev + delta));
      if (terminalRef.current) {
        terminalRef.current.options.fontSize = next;
      }
      invoke("set_font_size", { size: next }).catch(() => {});
      return next;
    });
  }, [terminalRef]);

  const handleSendFile = useCallback(async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({ multiple: false, title: i18n.t("serialControls.selectFileToSend") });
      if (!selected) return;

      const filePath = typeof selected === "string" ? selected : (selected as { path: string }).path;
      if (!filePath) return;

      setSendingFile(true);
      setSendFileProgress(null);

      terminalRef.current?.writeln(`\r\n\x1b[33m${i18n.t("serialControls.sendingFile", { path: filePath })}\x1b[0m`);
      const bytesSent = await invoke<number>("send_file", { path: filePath, delayMs: 50 });
      terminalRef.current?.writeln(`\r\n\x1b[32m${i18n.t("serialControls.fileSent", { bytes: bytesSent })}\x1b[0m\r\n`);
    } catch (e: any) {
      terminalRef.current?.writeln(`\r\n\x1b[31m${i18n.t("serialControls.sendFileError", { error: String(e) })}\x1b[0m\r\n`);
    } finally {
      setSendingFile(false);
      setSendFileProgress(null);
    }
  }, [terminalRef]);

  const handleLogToggle = useCallback(async () => {
    if (logging) {
      try {
        await invoke("log_stop");
        setLogging(false);
        terminalRef.current?.writeln(`\r\n\x1b[33m${i18n.t("serialControls.loggingStopped")}\x1b[0m`);
      } catch (e) {
        console.error("Failed to stop logging:", e);
      }
    } else {
      try {
        const { save } = await import("@tauri-apps/plugin-dialog");
        const selected = await save({
          title: i18n.t("serialControls.saveSessionLog"),
          defaultPath: "session.log",
          filters: [{ name: "Log files", extensions: ["log", "txt"] }],
        });
        if (!selected) return;

        const format = logTimestamped ? "timestamped" : "raw";
        await invoke("log_start", { path: selected, format });
        setLogging(true);
        terminalRef.current?.writeln(`\r\n\x1b[33m${i18n.t("serialControls.loggingTo", { path: selected })}\x1b[0m`);
      } catch (e) {
        console.error("Failed to start logging:", e);
      }
    }
  }, [logging, logTimestamped, terminalRef]);

  return {
    dtr, setDtr, rts, setRts, lineEnding, localEcho, fontSize,
    sendingFile, sendFileProgress, logging, logTimestamped, setLogTimestamped,
    handleToggleDtr, handleToggleRts, handleBreak,
    handleLineEndingChange, handleToggleEcho, handleFontSizeChange,
    handleSendFile, handleLogToggle, setSendFileProgress,
    localEchoRef,
  };
}
