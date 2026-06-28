import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { ArrowCounterClockwise, Plus, Trash, X } from "@phosphor-icons/react";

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
  show_sidebar: boolean;
  layout: string;
  show_hex_view: boolean;
  show_decoder: boolean;
  show_script: boolean;
  default_baud: number;
  default_data_bits: number;
  default_stop_bits: number;
  default_parity: string;
  default_flow_control: string;
  hex_color_rules: HexColorRule[];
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

const BAUD_RATES = [300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

export default function SettingsPanel({ open, onClose, onSettingsChanged }: SettingsPanelProps) {
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [plugins, setPlugins] = useState<JSONPluginInfo[]>([]);
  const [pluginError, setPluginError] = useState<string | null>(null);
  const [dictionaries, setDictionaries] = useState<ProtocolDictInfo[]>([]);
  const [dictError, setDictError] = useState<string | null>(null);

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
      invoke<AppSettings>("get_settings")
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
      invoke("update_settings", { settings: updated })
        .then(() => onSettingsChanged(updated))
        .catch(() => {});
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
      setSettings(defaults);
      onSettingsChanged(defaults);
    } catch {
      // ignore
    }
  };

  if (!open || !settings) return null;

  return (
    <div className="dialog-overlay" onClick={onClose} data-testid="settings-overlay">
      <div className="dialog settings-dialog" onClick={(e) => e.stopPropagation()}>
        <div className="settings-header">
          <span className="dialog-title">Settings</span>
          <button className="icon-button" onClick={onClose} title="Close" data-testid="settings-close">
            <X size={16} />
          </button>
        </div>

        <div className="settings-body">
          {/* -- Appearance -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">Appearance</h3>

            <div className="settings-row">
              <label>Font Family</label>
              <select
                className="form-select"
                value={settings.font_family}
                onChange={(e) => save({ ...settings, font_family: e.target.value })}
                data-testid="settings-font-family"
              >
                {FONT_FAMILIES.map((f) => (
                  <option key={f} value={f}>{f}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label>Font Size</label>
              <div className="settings-range-row">
                <input
                  type="range"
                  min={6}
                  max={72}
                  value={settings.font_size}
                  onChange={(e) => save({ ...settings, font_size: parseInt(e.target.value) })}
                  data-testid="settings-font-size"
                />
                <span className="settings-range-value" data-testid="settings-font-size-value">
                  {settings.font_size}px
                </span>
              </div>
            </div>

            <div className="settings-row">
              <label>Theme</label>
              <select
                className="form-select"
                value={settings.theme}
                onChange={(e) => save({ ...settings, theme: e.target.value })}
                data-testid="settings-theme"
              >
                <option value="dark">Dark</option>
                <option value="light">Light</option>
              </select>
            </div>

            <div className="settings-row">
              <label>Session Layout</label>
              <select
                className="form-select"
                value={settings.layout}
                onChange={(e) => save({ ...settings, layout: e.target.value })}
                data-testid="settings-layout"
              >
                <option value="sidebar">Sidebar</option>
                <option value="tabs">Tabs</option>
              </select>
            </div>
          </div>

          {/* -- Terminal -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">Terminal</h3>

            <div className="settings-row">
              <label>Line Ending</label>
              <select
                className="form-select"
                value={settings.line_ending}
                onChange={(e) => save({ ...settings, line_ending: e.target.value })}
                data-testid="settings-line-ending"
              >
                <option value="raw">Raw (no translation)</option>
                <option value="cr_to_crlf">CR &rarr; CRLF</option>
                <option value="cr_to_lf">CR &rarr; LF</option>
                <option value="lf_to_crlf">LF &rarr; CRLF</option>
              </select>
            </div>

            <div className="settings-row">
              <label className="settings-toggle-label">
                <input
                  type="checkbox"
                  checked={settings.local_echo}
                  onChange={(e) => save({ ...settings, local_echo: e.target.checked })}
                  data-testid="settings-local-echo"
                />
                Local Echo
              </label>
            </div>

            <div className="settings-row">
              <label className="settings-toggle-label">
                <input
                  type="checkbox"
                  checked={settings.echo_tx_gray}
                  onChange={(e) => save({ ...settings, echo_tx_gray: e.target.checked })}
                  data-testid="settings-echo-tx-gray"
                />
                Echo TX as gray
              </label>
            </div>

            <div className="settings-row">
              <label>Scrollback Lines</label>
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
                data-testid="settings-scrollback"
              />
            </div>
          </div>

          {/* -- Default Serial Config -- */}
          <div className="settings-section">
            <h3 className="settings-section-title">Default Serial Config</h3>

            <div className="settings-row">
              <label>Baud Rate</label>
              <select
                className="form-select"
                value={settings.default_baud}
                onChange={(e) => save({ ...settings, default_baud: parseInt(e.target.value) })}
                data-testid="settings-baud"
              >
                {BAUD_RATES.map((b) => (
                  <option key={b} value={b}>{b}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label>Data Bits</label>
              <select
                className="form-select"
                value={settings.default_data_bits}
                onChange={(e) => save({ ...settings, default_data_bits: parseInt(e.target.value) })}
                data-testid="settings-data-bits"
              >
                {[5, 6, 7, 8].map((v) => (
                  <option key={v} value={v}>{v}</option>
                ))}
              </select>
            </div>

            <div className="settings-row">
              <label>Stop Bits</label>
              <select
                className="form-select"
                value={settings.default_stop_bits}
                onChange={(e) => save({ ...settings, default_stop_bits: parseInt(e.target.value) })}
                data-testid="settings-stop-bits"
              >
                <option value={1}>1</option>
                <option value={2}>2</option>
              </select>
            </div>

            <div className="settings-row">
              <label>Parity</label>
              <select
                className="form-select"
                value={settings.default_parity}
                onChange={(e) => save({ ...settings, default_parity: e.target.value })}
                data-testid="settings-parity"
              >
                <option value="none">None</option>
                <option value="odd">Odd</option>
                <option value="even">Even</option>
              </select>
            </div>

            <div className="settings-row">
              <label>Flow Control</label>
              <select
                className="form-select"
                value={settings.default_flow_control}
                onChange={(e) => save({ ...settings, default_flow_control: e.target.value })}
                data-testid="settings-flow-control"
              >
                <option value="none">None</option>
                <option value="hardware">Hardware (RTS/CTS)</option>
                <option value="software">Software (XON/XOFF)</option>
              </select>
            </div>
          </div>

          {/* -- Hex View Colors -- */}
          <div className="settings-section">
            <div className="settings-section-header">
              <h3 className="settings-section-title">Hex View Colors</h3>
              <button
                className="btn btn-small"
                onClick={handleAddColorRule}
                data-testid="hex-color-add"
                title="Add a hex coloring rule"
              >
                <Plus size={14} />
                Add Rule
              </button>
            </div>
            <p className="settings-hint">
              Color specific byte values or ranges in the hex view (e.g. STX/ETX/ACK/NAK).
              The narrowest matching rule wins; bytes with no rule fall back to the default
              palette (printable=cyan, control=red, high=yellow).
            </p>
            {(settings.hex_color_rules ?? []).length === 0 ? (
              <p className="settings-empty">No coloring rules — using the default palette.</p>
            ) : (
              <ul className="settings-plugin-list" data-testid="hex-color-list">
                {(settings.hex_color_rules ?? []).map((rule, idx) => (
                  <li key={idx} className="settings-hex-rule" data-testid={`hex-color-rule-${idx}`}>
                    <input
                      type="text"
                      className="form-input hex-rule-label"
                      placeholder="Label"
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
                      data-testid={`hex-color-delete-${idx}`}
                      title="Remove rule"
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
              <h3 className="settings-section-title">Decoder Plugins</h3>
              <button
                className="btn btn-small"
                onClick={handleImportPlugin}
                data-testid="plugin-import"
                title="Import a JSON decoder plugin"
              >
                <Plus size={14} />
                Import…
              </button>
            </div>
            <p className="settings-hint">
              User-defined decoders with regex/hex patterns. Changes apply to all open sessions.
            </p>
            {pluginError && (
              <p className="settings-error" data-testid="plugin-error">{pluginError}</p>
            )}
            {plugins.length === 0 ? (
              <p className="settings-empty">No plugins loaded.</p>
            ) : (
              <ul className="settings-plugin-list" data-testid="plugin-list">
                {plugins.map((p) => (
                  <li key={p.id} className="settings-plugin-item">
                    <div className="settings-plugin-info">
                      <div className="settings-plugin-name">{p.name}</div>
                      {p.description && (
                        <div className="settings-plugin-desc">{p.description}</div>
                      )}
                      <div className="settings-plugin-meta">{p.rule_count} rule{p.rule_count === 1 ? "" : "s"}</div>
                    </div>
                    <button
                      className="icon-button"
                      onClick={() => handleDeletePlugin(p.id)}
                      data-testid={`plugin-delete-${p.id}`}
                      title="Remove plugin"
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
              <h3 className="settings-section-title">Protocol Dictionaries</h3>
              <button
                className="btn btn-small"
                onClick={handleImportDictionary}
                data-testid="dictionary-import"
                title="Import a Protocol Dictionary"
              >
                <Plus size={14} />
                Import…
              </button>
            </div>
            <p className="settings-hint">
              Schema-driven decoders for structured protocols (AT, NMEA, HL7, custom). Changes apply to all open sessions.
            </p>
            {dictError && (
              <p className="settings-error" data-testid="dictionary-error">{dictError}</p>
            )}
            {dictionaries.length === 0 ? (
              <p className="settings-empty">No protocol dictionaries loaded.</p>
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
                        {d.message_type_count} message type{d.message_type_count === 1 ? "" : "s"}
                      </div>
                    </div>
                    <button
                      className="icon-button"
                      onClick={() => handleDeleteDictionary(d.id)}
                      data-testid={`dictionary-delete-${d.id}`}
                      title="Remove dictionary"
                    >
                      <Trash size={14} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>

        <div className="settings-footer">
          <button className="btn btn-cancel" onClick={handleReset} data-testid="settings-reset">
            <ArrowCounterClockwise size={14} />
            Reset to Defaults
          </button>
        </div>
      </div>
    </div>
  );
}
