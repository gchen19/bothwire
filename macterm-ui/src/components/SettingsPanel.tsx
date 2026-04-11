import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowCounterClockwise, X } from "@phosphor-icons/react";

export interface AppSettings {
  font_size: number;
  font_family: string;
  line_ending: string;
  local_echo: boolean;
  scrollback: number;
  theme: string;
  show_sidebar: boolean;
  show_hex_view: boolean;
  show_decoder: boolean;
  show_script: boolean;
  default_baud: number;
  default_data_bits: number;
  default_stop_bits: number;
  default_parity: string;
  default_flow_control: string;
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

  useEffect(() => {
    if (open) {
      invoke<AppSettings>("get_settings")
        .then(setSettings)
        .catch(() => {});
    }
  }, [open]);

  const save = useCallback(
    (updated: AppSettings) => {
      setSettings(updated);
      invoke("update_settings", { settings: updated })
        .then(() => onSettingsChanged(updated))
        .catch(() => {});
    },
    [onSettingsChanged]
  );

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
