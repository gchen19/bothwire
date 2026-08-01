import { useState, useCallback, useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppSettings } from "../components/SettingsPanel";
import {
  getCachedSettings,
  setCachedSettings,
  persistSettingsDebounced,
} from "../settingsSync";

export interface PanelVisibility {
  showDialog: boolean;
  showSidebar: boolean;
  showHexView: boolean;
  showDecoder: boolean;
  showScript: boolean;
  showMacroList: boolean;
  showMacroEditor: boolean;
  showRouter: boolean;
  showModbus: boolean;
}

export interface PanelActions {
  setShowDialog: (v: boolean) => void;
  setShowSidebar: (v: boolean) => void;
  setShowHexView: (v: boolean) => void;
  setShowDecoder: (v: boolean) => void;
  setShowScript: (v: boolean) => void;
  setShowMacroList: (v: boolean) => void;
  setShowMacroEditor: (v: boolean) => void;
  setShowRouter: (v: boolean) => void;
  setShowModbus: (v: boolean) => void;
  toggleHexView: () => void;
  toggleDecoder: () => void;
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
  const [showSidebar, setShowSidebar] = useState(true);
  const [showHexView, setShowHexView] = useState(false);
  const [showDecoder, setShowDecoder] = useState(false);
  const [showScript, setShowScript] = useState(false);
  const [showMacroList, setShowMacroList] = useState(false);
  const [showMacroEditor, setShowMacroEditor] = useState(false);
  const [showRouter, setShowRouter] = useState(false);
  const [showModbus, setShowModbus] = useState(false);

  // Until the persisted settings have loaded, the state above is a guess —
  // writing it back would overwrite the user's real layout with defaults.
  const seededRef = useRef(false);

  const applyPanelSettings = useCallback((s: AppSettings) => {
    setCachedSettings(s);
    if (typeof s.show_sidebar === "boolean") setShowSidebar(s.show_sidebar);
    if (typeof s.show_hex_view === "boolean") setShowHexView(s.show_hex_view);
    if (typeof s.show_decoder === "boolean") setShowDecoder(s.show_decoder);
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
      cached.show_sidebar === showSidebar &&
      cached.show_hex_view === showHexView &&
      cached.show_decoder === showDecoder &&
      cached.show_script === showScript
    ) {
      return; // already on disk (seed / Settings save) — nothing to write
    }
    persistSettingsDebounced({
      show_sidebar: showSidebar,
      show_hex_view: showHexView,
      show_decoder: showDecoder,
      show_script: showScript,
    });
  }, [showSidebar, showHexView, showDecoder, showScript]);

  const toggleHexView = useCallback(() => setShowHexView((v) => !v), []);
  const toggleDecoder = useCallback(() => setShowDecoder((v) => !v), []);
  const toggleScript = useCallback(() => setShowScript((v) => !v), []);
  const toggleMacroList = useCallback(() => setShowMacroList((v) => !v), []);
  const toggleModbus = useCallback(() => setShowModbus((v) => !v), []);

  return {
    showDialog, setShowDialog,
    showSidebar, setShowSidebar,
    showHexView, setShowHexView,
    showDecoder, setShowDecoder,
    showScript, setShowScript,
    showMacroList, setShowMacroList,
    showMacroEditor, setShowMacroEditor,
    showRouter, setShowRouter,
    showModbus, setShowModbus,
    toggleHexView,
    toggleDecoder,
    toggleScript,
    toggleMacroList,
    toggleModbus,
    applyPanelSettings,
  };
}
