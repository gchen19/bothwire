use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Persistent application settings saved to ~/.config/binate/settings.json
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    #[serde(default = "default_font_size")]
    pub font_size: u32,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_line_ending")]
    pub line_ending: String,
    #[serde(default)]
    pub local_echo: bool,
    /// Echo outgoing TX bytes back into the terminal styled gray, so sent data is
    /// visually distinct from received data. Terminal-only: does not affect the
    /// hex view or session logger (mirrors the decoder ANSI-injection pattern).
    #[serde(default)]
    pub echo_tx_gray: bool,
    #[serde(default = "default_scrollback")]
    pub scrollback: u32,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub show_sidebar: bool,
    /// Session list layout: "sidebar" (vertical list) or "tabs" (horizontal tab strip).
    #[serde(default = "default_layout")]
    pub layout: String,
    #[serde(default)]
    pub show_hex_view: bool,
    #[serde(default)]
    pub show_decoder: bool,
    #[serde(default)]
    pub show_script: bool,
    #[serde(default = "default_baud")]
    pub default_baud: u32,
    #[serde(default = "default_data_bits")]
    pub default_data_bits: u8,
    #[serde(default = "default_stop_bits")]
    pub default_stop_bits: u8,
    #[serde(default = "default_parity")]
    pub default_parity: String,
    #[serde(default = "default_flow_control")]
    pub default_flow_control: String,
    /// Last-opened folder for the script batch runner (None = not yet set).
    #[serde(default)]
    pub batch_folder_path: Option<String>,
    /// Batch default: stop running remaining scripts after a failure.
    #[serde(default = "default_true")]
    pub batch_stop_on_failure: bool,
    /// Batch default: inter-script delay in whole seconds.
    #[serde(default)]
    pub batch_delay_sec: u32,
}

fn default_font_size() -> u32 {
    14
}
fn default_font_family() -> String {
    "JetBrains Mono".into()
}
fn default_line_ending() -> String {
    "cr_to_crlf".into()
}
fn default_scrollback() -> u32 {
    10000
}
fn default_theme() -> String {
    "dark".into()
}
fn default_true() -> bool {
    true
}
fn default_baud() -> u32 {
    115200
}
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}
fn default_parity() -> String {
    "none".into()
}
fn default_flow_control() -> String {
    "none".into()
}
fn default_layout() -> String {
    "sidebar".into()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_size: default_font_size(),
            font_family: default_font_family(),
            line_ending: default_line_ending(),
            local_echo: false,
            echo_tx_gray: false,
            scrollback: default_scrollback(),
            theme: default_theme(),
            show_sidebar: default_true(),
            layout: default_layout(),
            show_hex_view: false,
            show_decoder: false,
            show_script: false,
            default_baud: default_baud(),
            default_data_bits: default_data_bits(),
            default_stop_bits: default_stop_bits(),
            default_parity: default_parity(),
            default_flow_control: default_flow_control(),
            batch_folder_path: None,
            batch_stop_on_failure: true,
            batch_delay_sec: 0,
        }
    }
}

/// Manages loading, saving, and updating persistent settings.
pub struct SettingsStore {
    settings: AppSettings,
    file_path: PathBuf,
}

impl Default for SettingsStore {
    fn default() -> Self {
        SettingsStore {
            settings: AppSettings::default(),
            file_path: PathBuf::from("/tmp/binate-settings-test.json"),
        }
    }
}

impl SettingsStore {
    /// Load settings from the given path. Missing or corrupted files fall back to defaults.
    pub fn load(path: PathBuf) -> Self {
        let settings = if path.exists() {
            match std::fs::read_to_string(&path) {
                Ok(json) => serde_json::from_str(&json).unwrap_or_default(),
                Err(_) => AppSettings::default(),
            }
        } else {
            AppSettings::default()
        };
        Self {
            settings,
            file_path: path,
        }
    }

    /// Persist current settings to disk as JSON.
    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.file_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }
        let json = serde_json::to_string_pretty(&self.settings)
            .map_err(|e| format!("Failed to serialize settings: {}", e))?;
        std::fs::write(&self.file_path, json)
            .map_err(|e| format!("Failed to write settings: {}", e))
    }

    /// Return a clone of the current settings.
    pub fn get(&self) -> AppSettings {
        self.settings.clone()
    }

    /// Replace settings and persist to disk.
    pub fn update(&mut self, settings: AppSettings) -> Result<(), String> {
        self.settings = settings;
        self.save()
    }

    /// Reset to defaults and persist.
    pub fn reset(&mut self) -> Result<(), String> {
        self.settings = AppSettings::default();
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("binate-settings-test-{}.json", name))
    }

    fn cleanup(path: &PathBuf) {
        let _ = fs::remove_file(path);
    }

    #[test]
    fn test_default_settings() {
        let s = AppSettings::default();
        assert_eq!(s.font_size, 14);
        assert_eq!(s.font_family, "JetBrains Mono");
        assert_eq!(s.line_ending, "cr_to_crlf");
        assert!(!s.local_echo);
        assert!(!s.echo_tx_gray);
        assert_eq!(s.scrollback, 10000);
        assert_eq!(s.theme, "dark");
        assert!(s.show_sidebar);
        assert_eq!(s.layout, "sidebar");
        assert!(!s.show_hex_view);
        assert!(!s.show_decoder);
        assert!(!s.show_script);
        assert_eq!(s.default_baud, 115200);
        assert_eq!(s.default_data_bits, 8);
        assert_eq!(s.default_stop_bits, 1);
        assert_eq!(s.default_parity, "none");
        assert_eq!(s.default_flow_control, "none");
        assert_eq!(s.batch_folder_path, None);
        assert!(s.batch_stop_on_failure);
        assert_eq!(s.batch_delay_sec, 0);
    }

    #[test]
    fn test_batch_config_roundtrip() {
        let path = temp_path("batch-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.batch_folder_path = Some("/home/dev/scripts".into());
        store.settings.batch_stop_on_failure = false;
        store.settings.batch_delay_sec = 5;
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(
            store2.get().batch_folder_path.as_deref(),
            Some("/home/dev/scripts")
        );
        assert!(!store2.get().batch_stop_on_failure);
        assert_eq!(store2.get().batch_delay_sec, 5);

        cleanup(&path);
    }

    #[test]
    fn test_batch_config_defaults_when_missing_from_json() {
        let path = temp_path("batch-partial");
        cleanup(&path);
        // Legacy settings file written before batch fields existed.
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(s.batch_folder_path, None);
        assert!(s.batch_stop_on_failure);
        assert_eq!(s.batch_delay_sec, 0);

        cleanup(&path);
    }

    #[test]
    fn test_layout_roundtrip() {
        let path = temp_path("layout-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.layout = "tabs".into();
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().layout, "tabs");

        cleanup(&path);
    }

    #[test]
    fn test_layout_defaults_when_missing_from_json() {
        let path = temp_path("layout-partial");
        cleanup(&path);
        // Legacy settings file written before the layout field existed.
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().layout, "sidebar");

        cleanup(&path);
    }

    #[test]
    fn test_save_load_roundtrip() {
        let path = temp_path("roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.font_size = 20;
        store.settings.font_family = "Fira Code".into();
        store.settings.local_echo = true;
        store.settings.echo_tx_gray = true;
        store.settings.default_baud = 9600;
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().font_size, 20);
        assert_eq!(store2.get().font_family, "Fira Code");
        assert!(store2.get().local_echo);
        assert!(store2.get().echo_tx_gray);
        assert_eq!(store2.get().default_baud, 9600);

        cleanup(&path);
    }

    #[test]
    fn test_partial_json() {
        let path = temp_path("partial");
        cleanup(&path);

        // Write JSON with only some fields
        fs::write(&path, r#"{"font_size": 24, "theme": "light"}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(s.font_size, 24);
        assert_eq!(s.theme, "light");
        // Missing fields should use defaults
        assert_eq!(s.font_family, "JetBrains Mono");
        assert_eq!(s.scrollback, 10000);
        assert_eq!(s.default_baud, 115200);
        assert!(!s.local_echo);
        assert!(!s.echo_tx_gray);
        assert!(s.show_sidebar);

        cleanup(&path);
    }

    #[test]
    fn test_corrupted_json() {
        let path = temp_path("corrupted");
        cleanup(&path);

        fs::write(&path, "this is not json!!!{{{").unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        // Should fall back to all defaults
        assert_eq!(s, AppSettings::default());

        cleanup(&path);
    }

    #[test]
    fn test_update_persists() {
        let path = temp_path("update");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut settings = store.get();
        settings.font_size = 36;
        settings.scrollback = 50000;
        settings.show_hex_view = true;
        store.update(settings).unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().font_size, 36);
        assert_eq!(store2.get().scrollback, 50000);
        assert!(store2.get().show_hex_view);

        cleanup(&path);
    }

    #[test]
    fn test_reset() {
        let path = temp_path("reset");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.font_size = 48;
        store.settings.theme = "solarized".into();
        store.save().unwrap();

        store.reset().unwrap();
        assert_eq!(store.get(), AppSettings::default());

        // Verify persistence
        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get(), AppSettings::default());

        cleanup(&path);
    }
}
