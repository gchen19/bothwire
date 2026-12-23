import { useState, useRef, useCallback, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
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
  setSendFileProgress: (sessionId: string, v: { sent: number; total: number }) => void;
  setLogTimestamped: React.Dispatch<React.SetStateAction<boolean>>;
  /** Record what the backend says about a session's log: another client can
   *  start or stop it. */
  noteLogging: (sessionId: string, active: boolean) => void;
  /** Whether what is typed into this session is echoed locally. */
  echoes: (sessionId: string) => boolean;
  /**
   * Sync the toolbar's source-of-truth state (line ending, local echo, font
   * size) from a freshly-persisted {@link AppSettings} — e.g. after the Settings
   * panel saves, or on startup. Keeps the toolbar and Settings panel from
   * drifting. Does not re-persist (the caller already did).
   */
  applyAppSettings: (s: AppSettings) => void;
}

/** What belongs to one session rather than to the window. */
interface SessionControls {
  dtr?: boolean;
  rts?: boolean;
  localEcho?: boolean;
  logging?: boolean;
  sendingFile?: boolean;
  sendFileProgress?: { sent: number; total: number } | null;
}

interface UseSerialControlsArgs {
  /** The session on screen, which every control acts on; null when none is. */
  sessionId: string | null;
  /** Write a line into a session's terminal. */
  writeln: (sessionId: string, text: string) => void;
  setFontSize: (px: number) => void;
}

export default function useSerialControls({
  sessionId,
  writeln,
  setFontSize: applyFontSize,
}: UseSerialControlsArgs): SerialControlsState & SerialControlsActions {
  // Per session (gh #358). The ref is the truth, so a handler that finishes
  // after the user has switched away still updates the session it started on;
  // the state mirrors it for rendering.
  const controls = useRef<Record<string, SessionControls>>({});
  const [bySession, setBySession] = useState(controls.current);
  const update = useCallback((id: string, patch: SessionControls) => {
    const current = controls.current[id];
    const keys = Object.keys(patch) as (keyof SessionControls)[];
    if (current && keys.every((k) => current[k] === patch[k])) return;
    controls.current = { ...controls.current, [id]: { ...current, ...patch } };
    setBySession(controls.current);
  }, []);
  const shown = (sessionId && bySession[sessionId]) || {};
  // A port opens with both lines asserted.
  const { dtr = true, rts = true, logging = false, sendingFile = false } = shown;
  const sendFileProgress = shown.sendFileProgress ?? null;

  const [lineEnding, setLineEnding] = useState("cr_to_crlf");
  // What a session starts with; toggling one session's echo also moves it, for
  // the sessions opened after.
  const [defaultEcho, setDefaultEcho] = useState(false);
  const defaultEchoRef = useRef(false);
  const localEcho = shown.localEcho ?? defaultEcho;
  const [fontSize, setFontSize] = useState(14);
  const [logTimestamped, setLogTimestamped] = useState(false);

  // Once a session has been on screen its echo is its own, and toggling
  // another's leaves it alone.
  useEffect(() => {
    if (!sessionId || controls.current[sessionId]?.localEcho !== undefined) return;
    update(sessionId, { localEcho: defaultEcho });
  }, [sessionId, defaultEcho, update]);

  const echoes = useCallback(
    (id: string) => controls.current[id]?.localEcho ?? defaultEchoRef.current,
    []
  );
  const noteLogging = useCallback(
    (id: string, active: boolean) => update(id, { logging: active }),
    [update]
  );
  const setSendFileProgress = useCallback(
    (id: string, v: { sent: number; total: number }) => update(id, { sendFileProgress: v }),
    [update]
  );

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
    // A new default from Settings applies to every session. One that only
    // repeats what is known is the echo of a toggle here, which is one
    // session's.
    if (typeof s.local_echo === "boolean" && s.local_echo !== defaultEchoRef.current) {
      defaultEchoRef.current = s.local_echo;
      setDefaultEcho(s.local_echo);
      for (const id of Object.keys(controls.current)) update(id, { localEcho: s.local_echo });
    }
    if (typeof s.font_size === "number") setFontSize(s.font_size);
  }, [update]);

  // Seed the toolbar state from persisted settings on startup so it reflects
  // the saved values (not the hardcoded defaults above). Terminal-side options
  // (font family / scrollback) are applied by App.tsx, which owns the terminals.
  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => applyAppSettings(s))
      .catch(() => {});
  }, [applyAppSettings]);

  const handleToggleDtr = useCallback(async () => {
    if (!sessionId) return;
    const newVal = !dtr;
    try {
      await invoke("set_dtr", { level: newVal, sessionId });
      update(sessionId, { dtr: newVal });
    } catch (e) {
      console.error("Failed to set DTR:", e);
    }
  }, [dtr, sessionId, update]);

  const handleToggleRts = useCallback(async () => {
    if (!sessionId) return;
    const newVal = !rts;
    try {
      await invoke("set_rts", { level: newVal, sessionId });
      update(sessionId, { rts: newVal });
    } catch (e) {
      console.error("Failed to set RTS:", e);
    }
  }, [rts, sessionId, update]);

  const handleBreak = useCallback(async () => {
    if (!sessionId) return;
    try {
      await invoke("send_break", { sessionId });
    } catch (e) {
      console.error("Failed to send break:", e);
    }
  }, [sessionId]);

  const handleLineEndingChange = useCallback(async (mode: string) => {
    setLineEnding(mode);
    persistSettings({ line_ending: mode });
  }, []);

  const handleToggleEcho = useCallback(async () => {
    if (!sessionId) return;
    const newVal = !localEcho;
    update(sessionId, { localEcho: newVal });
    defaultEchoRef.current = newVal;
    setDefaultEcho(newVal);
    persistSettings({ local_echo: newVal });
  }, [localEcho, sessionId, update]);

  const handleFontSizeChange = useCallback((delta: number) => {
    setFontSize((prev) => {
      // Clamp to the same 6..72 range the Settings font-size slider uses, so the
      // two controls share one consistent range (single source of truth).
      const next = Math.max(6, Math.min(72, prev + delta));
      applyFontSize(next);
      // The hex and decoder panes size themselves from this too (gh #237), and
      // the stepper is the fast path — waiting for the settings round trip would
      // leave the panes a frame behind the terminal on every click.
      document.documentElement.style.setProperty("--terminal-font-size", `${next}px`);
      window.dispatchEvent(new Event(FONT_SIZE_EVENT));
      persistSettings({ font_size: next });
      return next;
    });
  }, [applyFontSize]);

  const handleSendFile = useCallback(async () => {
    if (!sessionId) return;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({ multiple: false, title: i18n.t("serialControls.selectFileToSend") });
      if (!selected) return;

      const filePath = typeof selected === "string" ? selected : (selected as { path: string }).path;
      if (!filePath) return;

      update(sessionId, { sendingFile: true, sendFileProgress: null });

      writeln(sessionId, `\r\n\x1b[33m${i18n.t("serialControls.sendingFile", { path: filePath })}\x1b[0m`);
      const bytesSent = await invoke<number>("send_file", { path: filePath, delayMs: 50, sessionId });
      writeln(sessionId, `\r\n\x1b[32m${i18n.t("serialControls.fileSent", { bytes: bytesSent })}\x1b[0m\r\n`);
    } catch (e: any) {
      writeln(sessionId, `\r\n\x1b[31m${i18n.t("serialControls.sendFileError", { error: String(e) })}\x1b[0m\r\n`);
    } finally {
      update(sessionId, { sendingFile: false, sendFileProgress: null });
    }
  }, [sessionId, update, writeln]);

  const handleLogToggle = useCallback(async () => {
    if (!sessionId) return;
    if (logging) {
      try {
        await invoke("log_stop", { sessionId });
        update(sessionId, { logging: false });
        writeln(sessionId, `\r\n\x1b[33m${i18n.t("serialControls.loggingStopped")}\x1b[0m`);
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
        await invoke("log_start", { path: selected, timestamped: logTimestamped, sessionId });
        update(sessionId, { logging: true });
        writeln(sessionId, `\r\n\x1b[33m${i18n.t("serialControls.loggingTo", { path: selected })}\x1b[0m`);
      } catch (e) {
        // Tell the user, not only the console. A console-only failure is how a
        // dead button survived this long (gh #265).
        console.error("Failed to start logging:", e);
        writeln(
          sessionId,
          `\r\n\x1b[31m${i18n.t("serialControls.loggingFailed", { error: String(e) })}\x1b[0m`
        );
      }
    }
  }, [logging, logTimestamped, sessionId, update, writeln]);

  return {
    dtr, rts, lineEnding, localEcho, fontSize,
    sendingFile, sendFileProgress, logging, logTimestamped, setLogTimestamped,
    handleToggleDtr, handleToggleRts, handleBreak,
    handleLineEndingChange, handleToggleEcho, handleFontSizeChange,
    handleSendFile, handleLogToggle, setSendFileProgress,
    noteLogging, echoes, applyAppSettings,
  };
}
