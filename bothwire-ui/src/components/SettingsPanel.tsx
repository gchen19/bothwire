import { useState, useEffect, useCallback, useId } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { defaultThemeFor, resolveMode, themesFor } from "../theme";
import { ArrowCounterClockwise, Plus, Trash, X, Warning } from "@phosphor-icons/react";
import { SUPPORTED_LOCALES, setLanguage } from "../i18n";
import { baudOptions } from "../baudRates";
import { dismissSettingsSaveError, flushSettings, saveSettings, setCachedSettings, useSettingsSaveError } from "../settingsSync";
import type { RecentConnection } from "../recents";
import {
  KEY_ACTIONS,
  KEY_CATEGORIES,
  platformDefaultKeybindings,
  resolveKeybindings,
  eventToShortcut,
  detectConflicts,
  warningsFor,
} from "../keybindings";
import useModalDialog from "../hooks/useModalDialog";

interface JSONPluginInfo {
  id: string;
  name: string;
  description?: string;
  rule_count: number;
}

interface ProtocolDictInfo {
  id: string;
  name: string;
  description?: string;
  vendor?: string;
  message_type_count: number;
}

/** A user-configurable hex-byte coloring rule (mirrors Rust `HexColorRule`). */
export interface HexColorRule {
  /** Inclusive lower bound (0..=255). For a single value, start === end. */
  start: number;
  /** Inclusive upper bound (0..=255). */
  end: number;
  /** CSS hex color, e.g. "#FF8800". */
  color: string;
  /** Optional human-readable label (e.g. "STX"). */
  label: string;
}

export interface AppSettings {
  font_size: number;
  font_family: string;
  line_ending: string;
  local_echo: boolean;
  echo_tx_gray: boolean;
  scrollback: number;
  theme: string;
  /** Default auto-reconnect for new serial sessions (gh #183). */
  auto_reconnect?: boolean;
  /** Theme mode: system | light | dark (gh #181). */
  mode?: string;
  theme_light?: string;
  theme_dark?: string;
  language: string;
  /** Sessions pane mode: "expanded" | "rail" | "hidden" (gh #192). */
  sidebar_mode: string;
  /** Expanded sessions-pane width in px (clamped 160..400 by the backend). */
  sidebar_width: number;
  layout: string;
  show_hex_view: boolean;
  show_decoder: boolean;
  /** Activity panel visibility (gh #230). */
  show_activity: boolean;
  /** Width (px) of the terminal pane; 0 = unset (gh #238). */
  terminal_pane_width: number;
  /** Height (px) of the script panel; 0 = unset (gh #238). */
  script_panel_height: number;
  show_script: boolean;
  default_baud: number;
  default_data_bits: number;
  default_stop_bits: number;
  default_parity: string;
  default_flow_control: string;
  hex_color_rules: HexColorRule[];
  /**
   * Recently-opened connections, most recent first (gh #240). The backend
   * bounds and de-duplicates this on every save, so a writer only has to get
   * the ordering right.
   */
  recent_connections?: RecentConnection[];
  keybindings?: Record<string, string>;
}

/** Clamp a number into the valid byte range 0..=255 (NaN → 0). */
function clampByte(n: number): number {
  if (isNaN(n)) return 0;
  return Math.max(0, Math.min(255, Math.trunc(n)));
}

/** Two-digit uppercase hex for a byte, e.g. 2 → "02". */
function toHex2(n: number): string {
  return clampByte(n).toString(16).toUpperCase().padStart(2, "0");
}

interface SettingsPanelProps {
  open: boolean;
  onClose: () => void;
  onSettingsChanged: (settings: AppSettings) => void;
}

const FONT_FAMILIES = [
  "JetBrains Mono",
  "Fira Code",
  "Cascadia Code",
  "monospace",
];

export default function SettingsPanel({ open, onClose, onSettingsChanged }: SettingsPanelProps) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [plugins, setPlugins] = useState<JSONPluginInfo[]>([]);
  const [pluginError, setPluginError] = useState<string | null>(null);
  const [dictionaries, setDictionaries] = useState<ProtocolDictInfo[]>([]);
  const [dictError, setDictError] = useState<string | null>(null);
  // action id currently being recorded ("Press keys…"), or null.
  const [recording, setRecording] = useState<string | null>(null);
  // Settings renders nothing until its settings arrive, so that — not `open` —
  // is when there is a dialog to move focus into.
  const dialog = useModalDialog(open && settings !== null, onClose);
  const titleId = useId();
  const saveError = useSettingsSaveError();
  const [resetError, setResetError] = useState<string | null>(null);

  const refreshPlugins = useCallback(() => {
    invoke<JSONPluginInfo[]>("json_plugins_list")
      .then((list) => {
        setPlugins(list);
        setPluginError(null);
      })
      .catch(() => {});
  }, []);

  const refreshDictionaries = useCallback(() => {
    invoke<ProtocolDictInfo[]>("protocol_dictionaries_list")
      .then((list) => {
        setDictionaries(list);
        setDictError(null);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (open) {
      setResetError(null);
      // Flush any debounced write (e.g. a panel toggle from a keybinding a
      // moment ago) before reading, so the panel never loads a stale struct and
      // then saves it back over the newer values (gh #193).
      flushSettings()
        .then(() => invoke<AppSettings>("get_settings"))
        .then(setSettings)
        .catch(() => {});
      refreshPlugins();
      refreshDictionaries();
    }
  }, [open, refreshPlugins, refreshDictionaries]);

  const handleImportPlugin = async () => {
    try {
      const selected = await openDialog({
        multiple: false,
        filters: [{ name: "JSON decoder plugin", extensions: ["json"] }],
      });
      if (typeof selected !== "string") return;
      await invoke<JSONPluginInfo>("json_plugin_import", { sourcePath: selected });
      refreshPlugins();
    } catch (e: unknown) {
      setPluginError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleDeletePlugin = async (id: string) => {
    try {
      await invoke("json_plugin_delete", { id });
      refreshPlugins();
    } catch (e: unknown) {
      setPluginError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleImportDictionary = async () => {
    try {
      const selected = await openDialog({
        multiple: false,
        filters: [{ name: "Protocol dictionary", extensions: ["json"] }],
      });
      if (typeof selected !== "string") return;
      await invoke<ProtocolDictInfo>("protocol_dictionary_import", { sourcePath: selected });
      refreshDictionaries();
    } catch (e: unknown) {
      setDictError(e instanceof Error ? e.message : String(e));
    }
  };

  const handleDeleteDictionary = async (id: string) => {
    try {
      await invoke("protocol_dictionary_delete", { id });
      refreshDictionaries();
    } catch (e: unknown) {
      setDictError(e instanceof Error ? e.message : String(e));
    }
  };

  const save = useCallback(
    (updated: AppSettings) => {
      setSettings(updated);
      setResetError(null);
      // Through the shared writer, so a later toolbar/panel write merges onto
      // what the panel just saved instead of an older struct. Applied even if
      // the save failed: the change holds until the app closes, and the panel
      // says it was not saved.
      void saveSettings(updated).then(() => onSettingsChanged(updated));
    },
    [onSettingsChanged]
  );

  const updateColorRules = useCallback(
    (rules: HexColorRule[]) => {
      if (!settings) return;
      save({ ...settings, hex_color_rules: rules });
    },
    [settings, save]
  );

  const handleAddColorRule = () => {
    if (!settings) return;
    const rules = settings.hex_color_rules ?? [];
    updateColorRules([
      ...rules,
      { start: 2, end: 2, color: "#FF8800", label: "" },
    ]);
  };

  const handleUpdateColorRule = (index: number, patch: Partial<HexColorRule>) => {
    if (!settings) return;
    const rules = (settings.hex_color_rules ?? []).map((r, i) =>
      i === index ? { ...r, ...patch } : r
    );
    updateColorRules(rules);
  };

  const handleDeleteColorRule = (index: number) => {
    if (!settings) return;
    const rules = (settings.hex_color_rules ?? []).filter((_, i) => i !== index);
    updateColorRules(rules);
  };

  const handleReset = async () => {
    try {
      const defaults = await invoke<AppSettings>("reset_settings");
      setResetError(null);
      dismissSettingsSaveError();
      setSettings(defaults);
      setCachedSettings(defaults);
      setLanguage(defaults.language);
      onSettingsChanged(defaults);
    } catch (e: unknown) {
      setResetError(e instanceof Error ? e.message : String(e));
    }
  };

  if (!open || !settings) return null;

  const keybindings = resolveKeybindings(settings.keybindings);
  const conflicts = detectConflicts(keybindings);

  const updateBinding = (actionId: string, shortcut: string) => {
    const next = { ...resolveKeybindings(settings.keybindings), [actionId]: shortcut };
    save({ ...settings, keybindings: next });
  };

  const resetBinding = (actionId: string) =>
    updateBinding(actionId, platformDefaultKeybindings()[actionId] ?? "");

  const handleRecordKey = (actionId: string, e: React.KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      setRecording(null);
      return;
    }
    if (e.key === "Backspace" || e.key === "Delete") {
      updateBinding(actionId, "");
      setRecording(null);
      return;
    }
    const shortcut = eventToShortcut(e);
    if (!shortcut) return; // bare modifier — keep waiting
    updateBinding(actionId, shortcut);
    setRecording(null);
  };

  return (
    <div className="dialog-overlay" onClick={onClose} data-testid="settings-overlay">
      <div
        className="dialog settings-dialog"
        onClick={(e) => e.stopPropagation()}
        {...dialog}
        aria-labelledby={titleId}
        data-testid="settings-dialog"
      >
        <div className="settings-header">
          <span className="dialog-title" id={titleId}>{t("settings.title")}</span>
          <button
            className="icon-button"
            onClick={onClose}
            title={t("common.close")}
            aria-label={t("common.close")}
            data-testid="settings-close"
          >
            <X size={16} />
          </button>
        </div>

        {saveError !== null && (
          <p className="settings-error" role="alert" data-testid="settings-save-error">
            {t("settings.saveFailed", { error: saveError })}
          </p>
        )}
        {resetError !== null && (
          <p className="settings-error" role="alert" data-testid="settings-reset-error">
            {t("settings.resetFailed", { error: resetError })}
          </p>
        )}

        <div className="settings-body">
          {/* -- Appearance -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">{t("settings.appearance")}</h3>

            <div className="settings-row">
              <label htmlFor="settings-language">{t("settings.language")}</label>
              <select
                className="form-select"
                value={settings.language}
                onChange={(e) => {
                  setLanguage(e.target.value);
                  save({ ...settings, language: e.target.value });
                }}
                id="settings-language"
                data-testid="settings-language"
              >
                {SUPPORTED_LOCALES.map((l) => (
                  <option key={l.value} value={l.value}>{l.label}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-font-family">{t("settings.fontFamily")}</label>
              <select
                className="form-select"
                value={settings.font_family}
                onChange={(e) => save({ ...settings, font_family: e.target.value })}
                id="settings-font-family"
                data-testid="settings-font-family"
              >
                {FONT_FAMILIES.map((f) => (
                  <option key={f} value={f}>{f}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-font-size">{t("settings.fontSize")}</label>
              <div className="settings-range-row">
                <input
                  type="range"
                  min={6}
                  max={72}
                  value={settings.font_size}
                  onChange={(e) => save({ ...settings, font_size: parseInt(e.target.value) })}
                  id="settings-font-size"
                  data-testid="settings-font-size"
                />
                <span className="settings-range-value" data-testid="settings-font-size-value">
                  {settings.font_size}px
                </span>
              </div>
            </div>

            {/* Mode picks the appearance; the two pickers below say *which*
                theme each appearance uses (gh #181). With one theme per
                appearance registered the pickers are trivial, but they are what
                make "system" mean "my dark theme at night, my light theme by
                day" rather than a hardcoded pair. */}
            <div className="settings-row">
              <label htmlFor="settings-theme-mode">{t("settings.themeMode")}</label>
              <select
                className="form-select"
                value={resolveMode(settings)}
                onChange={(e) =>
                  save({ ...settings, mode: e.target.value, theme: e.target.value })
                }
                id="settings-theme-mode"
                data-testid="settings-theme-mode"
              >
                <option value="dark">{t("settings.themeDark")}</option>
                <option value="light">{t("settings.themeLight")}</option>
                <option value="system">{t("settings.themeSystem")}</option>
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-theme-dark">{t("settings.themeDarkTheme")}</label>
              <select
                className="form-select"
                value={settings.theme_dark ?? defaultThemeFor("dark").name}
                onChange={(e) => save({ ...settings, theme_dark: e.target.value })}
                id="settings-theme-dark"
                data-testid="settings-theme-dark"
              >
                {themesFor("dark").map((theme) => (
                  <option key={theme.name} value={theme.name}>
                    {theme.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-theme-light">{t("settings.themeLightTheme")}</label>
              <select
                className="form-select"
                value={settings.theme_light ?? defaultThemeFor("light").name}
                onChange={(e) => save({ ...settings, theme_light: e.target.value })}
                id="settings-theme-light"
                data-testid="settings-theme-light"
              >
                {themesFor("light").map((theme) => (
                  <option key={theme.name} value={theme.name}>
                    {theme.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-layout">{t("settings.sessionLayout")}</label>
              <select
                className="form-select"
                value={settings.layout}
                onChange={(e) => save({ ...settings, layout: e.target.value })}
                id="settings-layout"
                data-testid="settings-layout"
              >
                <option value="sidebar">{t("settings.layoutSidebar")}</option>
                <option value="tabs">{t("settings.layoutTabs")}</option>
              </select>
            </div>
          </div>

          {/* -- Terminal -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">{t("settings.terminal")}</h3>

            <div className="settings-row">
              <label htmlFor="settings-line-ending">{t("settings.lineEnding")}</label>
              <select
                className="form-select"
                value={settings.line_ending}
                onChange={(e) => save({ ...settings, line_ending: e.target.value })}
                id="settings-line-ending"
                data-testid="settings-line-ending"
              >
                <option value="raw">{t("lineEnding.raw")}</option>
                <option value="cr_to_crlf">{t("lineEnding.crToCrlf")}</option>
                <option value="cr_to_lf">{t("lineEnding.crToLf")}</option>
                <option value="lf_to_crlf">{t("lineEnding.lfToCrlf")}</option>
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-local-echo">{t("settings.localEcho")}</label>
              <input
                type="checkbox"
                className="settings-checkbox"
                checked={settings.local_echo}
                onChange={(e) => save({ ...settings, local_echo: e.target.checked })}
                id="settings-local-echo"
                data-testid="settings-local-echo"
              />
            </div>

            <div className="settings-row">
              <label htmlFor="settings-echo-tx-gray">{t("settings.echoTxGray")}</label>
              <input
                type="checkbox"
                className="settings-checkbox"
                checked={settings.echo_tx_gray}
                onChange={(e) => save({ ...settings, echo_tx_gray: e.target.checked })}
                id="settings-echo-tx-gray"
                data-testid="settings-echo-tx-gray"
              />
            </div>

            <div className="settings-row">
              <label htmlFor="settings-scrollback">{t("settings.scrollbackLines")}</label>
              <input
                type="number"
                className="form-input"
                min={100}
                max={1000000}
                value={settings.scrollback}
                onChange={(e) => {
                  const v = parseInt(e.target.value);
                  if (!isNaN(v) && v >= 100 && v <= 1000000) {
                    save({ ...settings, scrollback: v });
                  }
                }}
                id="settings-scrollback"
                data-testid="settings-scrollback"
              />
            </div>
          </div>

          {/* -- Default Serial Config -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">{t("settings.defaultSerialConfig")}</h3>

            {/* Auto-reconnect is a *connection* default (gh #183), and it used
                to sit in Appearance wedged between Theme mode and the two theme
                pickers — splitting the one group in this dialog that most needs
                to read as a group (gh #241). */}
            <div className="settings-row">
              <label htmlFor="settings-auto-reconnect">{t("settings.autoReconnect")}</label>
              <input
                type="checkbox"
                className="settings-checkbox"
                checked={settings.auto_reconnect ?? false}
                onChange={(e) => save({ ...settings, auto_reconnect: e.target.checked })}
                id="settings-auto-reconnect"
                data-testid="settings-auto-reconnect"
              />
            </div>

            <div className="settings-row">
              <label htmlFor="settings-baud">{t("settings.baudRate")}</label>
              <select
                className="form-select"
                value={settings.default_baud}
                onChange={(e) => save({ ...settings, default_baud: parseInt(e.target.value) })}
                id="settings-baud"
                data-testid="settings-baud"
              >
                {baudOptions(settings.default_baud).map((b) => (
                  <option key={b} value={b}>{b}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-data-bits">{t("settings.dataBits")}</label>
              <select
                className="form-select"
                value={settings.default_data_bits}
                onChange={(e) => save({ ...settings, default_data_bits: parseInt(e.target.value) })}
                id="settings-data-bits"
                data-testid="settings-data-bits"
              >
                {[5, 6, 7, 8].map((v) => (
                  <option key={v} value={v}>{v}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-stop-bits">{t("settings.stopBits")}</label>
              <select
                className="form-select"
                value={settings.default_stop_bits}
                onChange={(e) => save({ ...settings, default_stop_bits: parseInt(e.target.value) })}
                id="settings-stop-bits"
                data-testid="settings-stop-bits"
              >
                <option value={1}>1</option>
                <option value={2}>2</option>
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-parity">{t("settings.parity")}</label>
              <select
                className="form-select"
                value={settings.default_parity}
                onChange={(e) => save({ ...settings, default_parity: e.target.value })}
                id="settings-parity"
                data-testid="settings-parity"
              >
                <option value="none">{t("settings.parityNone")}</option>
                <option value="odd">{t("settings.parityOdd")}</option>
                <option value="even">{t("settings.parityEven")}</option>
              </select>
            </div>

            <div className="settings-row">
              <label htmlFor="settings-flow-control">{t("settings.flowControl")}</label>
              <select
                className="form-select"
                value={settings.default_flow_control}
                onChange={(e) => save({ ...settings, default_flow_control: e.target.value })}
                id="settings-flow-control"
                data-testid="settings-flow-control"
              >
                <option value="none">{t("settings.flowNone")}</option>
                <option value="hardware">{t("settings.flowHardware")}</option>
                <option value="software">{t("settings.flowSoftware")}</option>
              </select>
            </div>
          </div>

          {/* -- Hex View Colors -- */}
          <div className="settings-section">
            <div className="settings-section-header">
              <h3 className="settings-section-title">{t("settings.hexViewColors")}</h3>
              <button
                className="btn btn-small"
                onClick={handleAddColorRule}
                data-testid="hex-color-add"
                title={t("settings.addColorRuleTitle")}
              >
                <Plus size={14} />
                {t("settings.addRule")}
              </button>
            </div>
            <p className="settings-hint">
              {t("settings.hexColorsHint")}
            </p>
            {(settings.hex_color_rules ?? []).length === 0 ? (
              <p className="settings-empty">{t("settings.noColorRules")}</p>
            ) : (
              <ul className="settings-plugin-list" data-testid="hex-color-list">
                {(settings.hex_color_rules ?? []).map((rule, idx) => (
                  <li key={idx} className="settings-hex-rule" data-testid={`hex-color-rule-${idx}`}>
                    <input
                      type="text"
                      className="form-input hex-rule-label"
                      placeholder={t("settings.colorRuleLabelPlaceholder")}
                      value={rule.label}
                      onChange={(e) => handleUpdateColorRule(idx, { label: e.target.value })}
                      data-testid={`hex-color-label-${idx}`}
                    />
                    <span className="hex-rule-range">
                      <label>0x</label>
                      <input
                        type="text"
                        className="form-input hex-rule-byte"
                        value={toHex2(rule.start)}
                        onChange={(e) =>
                          handleUpdateColorRule(idx, { start: clampByte(parseInt(e.target.value, 16)) })
                        }
                        data-testid={`hex-color-start-${idx}`}
                      />
                      <span className="hex-rule-dash">–</span>
                      <label>0x</label>
                      <input
                        type="text"
                        className="form-input hex-rule-byte"
                        value={toHex2(rule.end)}
                        onChange={(e) =>
                          handleUpdateColorRule(idx, { end: clampByte(parseInt(e.target.value, 16)) })
                        }
                        data-testid={`hex-color-end-${idx}`}
                      />
                    </span>
                    <input
                      type="color"
                      className="hex-rule-color"
                      value={rule.color}
                      onChange={(e) => handleUpdateColorRule(idx, { color: e.target.value })}
                      data-testid={`hex-color-swatch-${idx}`}
                    />
                    <button
                      className="icon-button"
                      onClick={() => handleDeleteColorRule(idx)}
                      aria-label={t("settings.removeColorRule")}
                      data-testid={`hex-color-delete-${idx}`}
                      title={t("settings.removeColorRule")}
                    >
                      <Trash size={14} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {/* -- Decoder Plugins -- */}
          <div className="settings-section">
            <div className="settings-section-header">
              <h3 className="settings-section-title">{t("settings.decoderPlugins")}</h3>
              <button
                className="btn btn-small"
                onClick={handleImportPlugin}
                data-testid="plugin-import"
                title={t("settings.importPluginTitle")}
              >
                <Plus size={14} />
                {t("common.import")}
              </button>
            </div>
            <p className="settings-hint">
              {t("settings.pluginsHint")}
            </p>
            {pluginError && (
              <p className="settings-error" data-testid="plugin-error">{pluginError}</p>
            )}
            {plugins.length === 0 ? (
              <p className="settings-empty">{t("settings.noPlugins")}</p>
            ) : (
              <ul className="settings-plugin-list" data-testid="plugin-list">
                {plugins.map((p) => (
                  <li key={p.id} className="settings-plugin-item">
                    <div className="settings-plugin-info">
                      <div className="settings-plugin-name">{p.name}</div>
                      {p.description && (
                        <div className="settings-plugin-desc">{p.description}</div>
                      )}
                      <div className="settings-plugin-meta">{t("settings.rule", { count: p.rule_count })}</div>
                    </div>
                    <button
                      className="icon-button"
                      onClick={() => handleDeletePlugin(p.id)}
                      aria-label={t("settings.removePlugin")}
                      data-testid={`plugin-delete-${p.id}`}
                      title={t("settings.removePlugin")}
                    >
                      <Trash size={14} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {/* -- Protocol Dictionaries -- */}
          <div className="settings-section">
            <div className="settings-section-header">
              <h3 className="settings-section-title">{t("settings.protocolDictionaries")}</h3>
              <button
                className="btn btn-small"
                onClick={handleImportDictionary}
                data-testid="dictionary-import"
                title={t("settings.importDictionaryTitle")}
              >
                <Plus size={14} />
                {t("common.import")}
              </button>
            </div>
            <p className="settings-hint">
              {t("settings.dictionariesHint")}
            </p>
            {dictError && (
              <p className="settings-error" data-testid="dictionary-error">{dictError}</p>
            )}
            {dictionaries.length === 0 ? (
              <p className="settings-empty">{t("settings.noDictionaries")}</p>
            ) : (
              <ul className="settings-plugin-list" data-testid="dictionary-list">
                {dictionaries.map((d) => (
                  <li key={d.id} className="settings-plugin-item">
                    <div className="settings-plugin-info">
                      <div className="settings-plugin-name">
                        {d.name}
                        {d.vendor && <span className="settings-plugin-vendor"> · {d.vendor}</span>}
                      </div>
                      {d.description && (
                        <div className="settings-plugin-desc">{d.description}</div>
                      )}
                      <div className="settings-plugin-meta">
                        {t("settings.messageType", { count: d.message_type_count })}
                      </div>
                    </div>
                    <button
                      className="icon-button"
                      onClick={() => handleDeleteDictionary(d.id)}
                      aria-label={t("settings.removeDictionary")}
                      data-testid={`dictionary-delete-${d.id}`}
                      title={t("settings.removeDictionary")}
                    >
                      <Trash size={14} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {/* -- Keyboard Shortcuts -- */}
          <div className="settings-section" data-testid="keybindings-section">
            <h3 className="settings-section-title">{t("settings.keyboardShortcuts")}</h3>
            <p className="settings-hint">
              {t("settings.keyboardShortcutsHint")}
            </p>
            {KEY_CATEGORIES.map((category) => (
              <div key={category} className="keybindings-group">
                <div className="keybindings-group-title">{category}</div>
                {KEY_ACTIONS.filter((a) => a.category === category).map((action) => {
                  const shortcut = keybindings[action.id] ?? "";
                  const isRecording = recording === action.id;
                  const conflicting =
                    shortcut !== "" && (conflicts[shortcut]?.length ?? 0) > 1;
                  const warnings = warningsFor(shortcut);
                  const isDefault =
                    shortcut === (platformDefaultKeybindings()[action.id] ?? "");
                  return (
                    <div
                      key={action.id}
                      className="settings-row keybinding-row"
                      data-testid={`keybinding-row-${action.id}`}
                    >
                      <label>{action.label}</label>
                      <div className="keybinding-controls">
                        <button
                          type="button"
                          className={`keybinding-key ${isRecording ? "recording" : ""} ${
                            conflicting ? "conflict" : ""
                          }`}
                          onClick={() => setRecording(action.id)}
                          onKeyDown={(e) =>
                            isRecording ? handleRecordKey(action.id, e) : undefined
                          }
                          title={
                            conflicting
                              ? t("settings.keybindingConflict")
                              : warnings.join("; ") || t("settings.keybindingClickToRebind")
                          }
                          data-testid={`keybinding-button-${action.id}`}
                        >
                          {isRecording
                            ? t("settings.keybindingPressKeys")
                            : shortcut || <span className="keybinding-unbound">{t("settings.keybindingUnbound")}</span>}
                        </button>
                        {(conflicting || warnings.length > 0) && (
                          <Warning
                            size={14}
                            weight="fill"
                            className="keybinding-warning-icon"
                            data-testid={`keybinding-warning-${action.id}`}
                          />
                        )}
                        <button
                          type="button"
                          className="icon-button"
                          onClick={() => resetBinding(action.id)}
                          disabled={isDefault}
                          title={t("settings.keybindingResetToDefault")}
                          aria-label={`${t("settings.keybindingResetToDefault")}: ${action.label}`}
                          data-testid={`keybinding-reset-${action.id}`}
                        >
                          <ArrowCounterClockwise size={14} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        </div>

        <div className="settings-footer">
          <button className="btn btn-cancel" onClick={handleReset} data-testid="settings-reset">
            <ArrowCounterClockwise size={14} />
            {t("settings.resetToDefaults")}
          </button>
        </div>
      </div>
    </div>
  );
}
