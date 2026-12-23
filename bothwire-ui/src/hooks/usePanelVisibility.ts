import { useState, useCallback, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SidebarMode } from "../components/Sidebar";
import { nextSidebarMode, normalizeSidebarMode } from "../components/Sidebar";
import type { AppSettings } from "../components/SettingsPanel";
import {
  getCachedSettings,
  setCachedSettings,
  persistSettingsDebounced,
} from "../settingsSync";

export interface PanelVisibility {
  showDialog: boolean;
  /**
   * Sessions-pane mode (gh #192) — supersedes the old boolean `showSidebar`:
   * expanded (resizable list) → rail (icon strip) → hidden.
   */
  sidebarMode: SidebarMode;
  showHexView: boolean;
  showDecoder: boolean;
  /** Activity panel — who touched this session, and when (gh #230). */
  showActivity: boolean;
  /**
   * Width (px) of the terminal pane beside the hex/decoder column, or `null`
   * for the default half split (gh #238). Persisted, so opening the hex pane
   * no longer re-halves the terminal on every restart.
   */
  terminalPaneWidth: number | null;
  /** Height (px) of the script panel, or `null` for its default (gh #238). */
  scriptPanelHeight: number | null;
  showScript: boolean;
  showMacroList: boolean;
  showMacroEditor: boolean;
  showRouter: boolean;
  showModbus: boolean;
}

export interface PanelActions {
  setShowDialog: (v: boolean) => void;
  setSidebarMode: (m: SidebarMode) => void;
  /** Advance the sessions pane one step through expanded → rail → hidden. */
  cycleSidebarMode: () => void;
  setShowHexView: (v: boolean) => void;
  setShowDecoder: (v: boolean) => void;
  setShowActivity: (v: boolean) => void;
  setTerminalPaneWidth: (v: number | null) => void;
  setScriptPanelHeight: (v: number | null) => void;
  setShowScript: (v: boolean) => void;
  setShowMacroList: (v: boolean) => void;
  setShowMacroEditor: (v: boolean) => void;
  setShowRouter: (v: boolean) => void;
  setShowModbus: (v: boolean) => void;
  toggleHexView: () => void;
  toggleDecoder: () => void;
  toggleActivity: () => void;
  toggleScript: () => void;
  toggleMacroList: () => void;
  toggleModbus: () => void;
  /**
   * Sync panel visibility from a freshly-persisted {@link AppSettings} — e.g.
   * after the Settings panel saves or Reset to Defaults. Does not re-persist
   * (the caller already wrote it); the write-back effect sees the state already
   * matches the cache and stays quiet.
   */
  applyPanelSettings: (s: AppSettings) => void;
}

export default function usePanelVisibility(): PanelVisibility & PanelActions {
  const [showDialog, setShowDialog] = useState(false);
  // The defaults below mirror `AppSettings::default()` on the Rust side; the
  // mount effect replaces them with the persisted values once they load.
  const [sidebarMode, setSidebarMode] = useState<SidebarMode>("expanded");
  const [showHexView, setShowHexView] = useState(false);
  const [showDecoder, setShowDecoder] = useState(false);
  const [showActivity, setShowActivity] = useState(false);
  // 0 on the Rust side means "unset"; `null` here, so the splitter can tell
  // "no preference" from a real width and fall back to its half split.
  const [terminalPaneWidth, setTerminalPaneWidth] = useState<number | null>(null);
  const [scriptPanelHeight, setScriptPanelHeight] = useState<number | null>(null);
  const [showScript, setShowScript] = useState(false);
  const [showMacroList, setShowMacroList] = useState(false);
  const [showMacroEditor, setShowMacroEditor] = useState(false);
  const [showRouter, setShowRouter] = useState(false);
  const [showModbus, setShowModbus] = useState(false);

  const cycleSidebarMode = useCallback(
    () => setSidebarMode((m) => nextSidebarMode(m)),
    []
  );

  // Until the persisted settings have loaded, the state above is a guess —
  // writing it back would overwrite the user's real layout with defaults.
  const seededRef = useRef(false);

  const applyPanelSettings = useCallback((s: AppSettings) => {
    setCachedSettings(s);
    if (typeof s.sidebar_mode === "string") {
      setSidebarMode(normalizeSidebarMode(s.sidebar_mode));
    }
    if (typeof s.show_hex_view === "boolean") setShowHexView(s.show_hex_view);
    if (typeof s.show_decoder === "boolean") setShowDecoder(s.show_decoder);
    if (typeof s.show_activity === "boolean") setShowActivity(s.show_activity);
    if (typeof s.terminal_pane_width === "number") {
      setTerminalPaneWidth(s.terminal_pane_width > 0 ? s.terminal_pane_width : null);
    }
    if (typeof s.script_panel_height === "number") {
      setScriptPanelHeight(s.script_panel_height > 0 ? s.script_panel_height : null);
    }
    if (typeof s.show_script === "boolean") setShowScript(s.show_script);
  }, []);

  // Seed from the persisted settings on startup so the workspace opens the way
  // the user left it (gh #193).
  useEffect(() => {
    invoke<AppSettings>("get_settings")
      .then((s) => {
        if (s) applyPanelSettings(s);
      })
      .catch(() => {})
      .finally(() => {
        seededRef.current = true;
      });
  }, [applyPanelSettings]);

  // Whole pixels, 0 for unset: the backend's fields are integers and it rejects
  // the whole struct over a fractional one. A drag on a scaled display gives
  // fractions (gh #356).
  const savedTerminalWidth = Math.round(terminalPaneWidth ?? 0);
  const savedScriptHeight = Math.round(scriptPanelHeight ?? 0);

  // Write back whenever visibility changes. Living in an effect rather than in
  // each toggle means toolbar buttons, keybindings and direct `setShowX` calls
  // are all covered by one code path — the toggles are driven from several
  // places, and only the resulting state is common to all of them. Debounced so
  // holding down a toggle shortcut doesn't thrash settings.json.
  //
  // New persisted panel state hangs off here: add the field to the dependency
  // list, the equality check, and the patch below, and both seeding (via
  // `applyPanelSettings`) and write-back come for free.
  useEffect(() => {
    if (!seededRef.current) return;
    const cached = getCachedSettings();
    if (
      cached &&
      cached.sidebar_mode === sidebarMode &&
      cached.show_hex_view === showHexView &&
      cached.show_decoder === showDecoder &&
      cached.show_activity === showActivity &&
      cached.terminal_pane_width === savedTerminalWidth &&
      cached.script_panel_height === savedScriptHeight &&
      cached.show_script === showScript
    ) {
      return; // already on disk (seed / Settings save) — nothing to write
    }
    persistSettingsDebounced({
      sidebar_mode: sidebarMode,
      show_hex_view: showHexView,
      show_decoder: showDecoder,
      show_activity: showActivity,
      show_script: showScript,
      terminal_pane_width: savedTerminalWidth,
      script_panel_height: savedScriptHeight,
    });
  }, [
    sidebarMode,
    showHexView,
    showDecoder,
    showActivity,
    showScript,
    savedTerminalWidth,
    savedScriptHeight,
  ]);

  const toggleHexView = useCallback(() => setShowHexView((v) => !v), []);
  const toggleDecoder = useCallback(() => setShowDecoder((v) => !v), []);
  const toggleActivity = useCallback(() => setShowActivity((v) => !v), []);
  const toggleScript = useCallback(() => setShowScript((v) => !v), []);
  const toggleMacroList = useCallback(() => setShowMacroList((v) => !v), []);
  const toggleModbus = useCallback(() => setShowModbus((v) => !v), []);

  return {
    showDialog, setShowDialog,
    sidebarMode, setSidebarMode, cycleSidebarMode,
    showHexView, setShowHexView,
    showDecoder, setShowDecoder,
    showActivity, setShowActivity,
    terminalPaneWidth, setTerminalPaneWidth,
    scriptPanelHeight, setScriptPanelHeight,
    showScript, setShowScript,
    showMacroList, setShowMacroList,
    showMacroEditor, setShowMacroEditor,
    showRouter, setShowRouter,
    showModbus, setShowModbus,
    toggleHexView,
    toggleDecoder,
    toggleActivity,
    toggleScript,
    toggleMacroList,
    toggleModbus,
    applyPanelSettings,
  };
}
