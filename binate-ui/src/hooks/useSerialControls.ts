import { useState, useRef, useCallback, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import type { AppSettings } from "../components/SettingsPanel";
import { persistSettings, setCachedSettings } from "../settingsSync";
import i18n from "../i18n";
import { FONT_SIZE_EVENT } from "./useViewerMetrics";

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
  /**
   * Sync the toolbar's source-of-truth state (line ending, local echo, font
   * size) from a freshly-persisted {@link AppSettings} — e.g. after the Settings
   * panel saves, or on startup. Keeps the toolbar and Settings panel from
   * drifting. Does not re-persist (the caller already did).
   */
  applyAppSettings: (s: AppSettings) => void;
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

  // Toolbar-originated changes are persisted as a whole-struct
  // `update_settings` (the backend replaces the whole struct) merged onto the
  // process-wide cache in `settingsSync`. The cache is shared with the other
  // settings writers (notably panel visibility, gh #193) so neither clobbers
  // the other's fields. `update_settings` also applies the relevant fields to
  // the backend's live state (line ending, local echo, font size), so no
  // narrow command is needed.

  const applyAppSettings = useCallback((s: AppSettings) => {
    setCachedSettings(s);
    if (typeof s.line_ending === "string") setLineEnding(s.line_ending);
    if (typeof s.local_echo === "boolean") {
      setLocalEcho(s.local_echo);
      localEchoRef.current = s.local_echo;
    }
    if (typeof s.font_size === "number") setFontSize(s.font_size);
  }, []);

  // Seed the toolbar state from persisted settings on startup so it reflects
  // the saved values (not the hardcoded defaults above). Terminal-side options
  // (font family / scrollback) are applied by App.tsx, which owns the terminal.
  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => applyAppSettings(s))
      .catch(() => {});
  }, [applyAppSettings]);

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
    setLineEnding(mode);
    persistSettings({ line_ending: mode });
  }, []);

  const handleToggleEcho = useCallback(async () => {
    const newVal = !localEcho;
    setLocalEcho(newVal);
    localEchoRef.current = newVal;
    persistSettings({ local_echo: newVal });
  }, [localEcho]);

  const handleFontSizeChange = useCallback((delta: number) => {
    setFontSize((prev) => {
      // Clamp to the same 6..72 range the Settings font-size slider uses, so the
      // two controls share one consistent range (single source of truth).
      const next = Math.max(6, Math.min(72, prev + delta));
      if (terminalRef.current) {
        terminalRef.current.options.fontSize = next;
      }
      // The hex and decoder panes size themselves from this too (gh #237), and
      // the stepper is the fast path — waiting for the settings round trip would
      // leave the panes a frame behind the terminal on every click.
      document.documentElement.style.setProperty("--terminal-font-size", `${next}px`);
      window.dispatchEvent(new Event(FONT_SIZE_EVENT));
      persistSettings({ font_size: next });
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

        // `timestamped`, not `format`: Tauri resolves command arguments by
        // parameter name, and `log_start` takes a required `timestamped: bool`
        // (lib.rs). Sending `format` left it missing, so every call was rejected
        // before the body ran and the button silently did nothing (gh #265).
        await invoke("log_start", { path: selected, timestamped: logTimestamped });
        setLogging(true);
        terminalRef.current?.writeln(`\r\n\x1b[33m${i18n.t("serialControls.loggingTo", { path: selected })}\x1b[0m`);
      } catch (e) {
        // Tell the user, not only the console. A console-only failure is how a
        // dead button survived this long (gh #265).
        console.error("Failed to start logging:", e);
        terminalRef.current?.writeln(
          `\r\n\x1b[31m${i18n.t("serialControls.loggingFailed", { error: String(e) })}\x1b[0m`
        );
      }
    }
  }, [logging, logTimestamped, terminalRef]);

  return {
    dtr, setDtr, rts, setRts, lineEnding, localEcho, fontSize,
    sendingFile, sendFileProgress, logging, logTimestamped, setLogTimestamped,
    handleToggleDtr, handleToggleRts, handleBreak,
    handleLineEndingChange, handleToggleEcho, handleFontSizeChange,
    handleSendFile, handleLogToggle, setSendFileProgress,
    localEchoRef, applyAppSettings,
  };
}
