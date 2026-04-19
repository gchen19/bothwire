//! Modbus client configuration + persisted device profiles.
//!
//! Ported from `MacTerm/Models/ModbusClientConfig.swift`. The Swift struct
//! is a runtime-only value type; on the Rust side we also persist named
//! device profiles (transport, unit ID, poll interval, register table with
//! labels) so the UI can recall a specific device layout across sessions.
//!
//! Profiles live at `~/.config/macterm/modbus-clients.json` — one JSON file
//! holding a Vec of `ModbusDeviceProfile`, matching the pattern in
//! `profiles.rs`.

use crate::modbus::client::{RegisterDataType, WordOrder};
use crate::serial::SerialConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Transport family for a Modbus client session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModbusTransportType {
    SerialRtu,
    SerialAscii,
    Tcp,
    /// RTU frames tunnelled over a TCP socket (Moxa/Lantronix gateways).
    TcpTunnel,
}

impl Default for ModbusTransportType {
    fn default() -> Self {
        Self::SerialRtu
    }
}

/// Runtime configuration for a Modbus client session. This struct crosses the
/// Tauri boundary via `modbus_connect(config)` in step 4.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModbusClientConfig {
    pub transport_type: ModbusTransportType,

    /// Serial port path (for RTU and ASCII transports).
    #[serde(default)]
    pub serial_port: String,

    /// Serial line settings (for RTU and ASCII transports).
    #[serde(default)]
    pub serial_config: SerialConfig,

    /// TCP host (for TCP transport).
    #[serde(default)]
    pub tcp_host: String,

    /// TCP port (for TCP transport). Default Modbus TCP port 502.
    #[serde(default = "default_tcp_port")]
    pub tcp_port: u16,

    /// Modbus unit ID (slave address). 1-247 typical, 0 = broadcast.
    #[serde(default = "default_unit_id")]
    pub unit_id: u8,

    /// Request timeout in milliseconds.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,

    /// Retry count on timeout/error.
    #[serde(default)]
    pub retries: usize,
}

impl Default for ModbusClientConfig {
    fn default() -> Self {
        Self {
            transport_type: ModbusTransportType::SerialRtu,
            serial_port: String::new(),
            serial_config: SerialConfig::default(),
            tcp_host: String::new(),
            tcp_port: default_tcp_port(),
            unit_id: default_unit_id(),
            timeout_ms: default_timeout_ms(),
            retries: 0,
        }
    }
}

fn default_tcp_port() -> u16 {
    502
}
fn default_unit_id() -> u8 {
    1
}
fn default_timeout_ms() -> u64 {
    1000
}
fn default_poll_interval_ms() -> u64 {
    500
}

/// A user-supplied annotation for a register (typed view + label).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegisterAnnotation {
    pub address: u16,
    #[serde(default)]
    pub label: String,
    pub data_type: RegisterDataType,
    #[serde(default = "default_word_order")]
    pub word_order: WordOrder,
}

fn default_word_order() -> WordOrder {
    WordOrder::BigEndian
}

/// A persisted Modbus device profile — connection config plus register table.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModbusDeviceProfile {
    pub id: String,
    pub name: String,

    #[serde(flatten)]
    pub config: ModbusClientConfig,

    #[serde(default = "default_poll_interval_ms")]
    pub poll_interval_ms: u64,

    #[serde(default)]
    pub registers: Vec<RegisterAnnotation>,

    #[serde(default)]
    pub last_used: Option<String>,
}

/// Persisted list of Modbus device profiles.
pub struct ModbusProfileStore {
    profiles: Vec<ModbusDeviceProfile>,
    file_path: PathBuf,
}

impl ModbusProfileStore {
    /// Load from a JSON file. Returns an empty store if the file is missing
    /// or unparseable.
    pub fn load(path: PathBuf) -> Self {
        let profiles = if path.exists() {
            match fs::read_to_string(&path) {
                Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        Self {
            profiles,
            file_path: path,
        }
    }

    /// Persist to disk.
    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config dir: {}", e))?;
        }
        let json = serde_json::to_string_pretty(&self.profiles)
            .map_err(|e| format!("Failed to serialize modbus profiles: {}", e))?;
        fs::write(&self.file_path, json)
            .map_err(|e| format!("Failed to write modbus profiles: {}", e))?;
        Ok(())
    }

    /// List profiles sorted by last_used (most recent first, unused last).
    pub fn list(&self) -> Vec<ModbusDeviceProfile> {
        let mut sorted = self.profiles.clone();
        sorted.sort_by(|a, b| match (&a.last_used, &b.last_used) {
            (Some(a_ts), Some(b_ts)) => b_ts.cmp(a_ts),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.name.cmp(&b.name),
        });
        sorted
    }

    /// Add or update by id.
    pub fn add(&mut self, profile: ModbusDeviceProfile) {
        if let Some(idx) = self.profiles.iter().position(|p| p.id == profile.id) {
            self.profiles[idx] = profile;
        } else {
            self.profiles.push(profile);
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let len_before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        self.profiles.len() < len_before
    }

    pub fn get(&self, id: &str) -> Option<&ModbusDeviceProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn mark_used(&mut self, id: &str) -> bool {
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.last_used = Some(chrono::Utc::now().to_rfc3339());
            true
        } else {
            false
        }
    }
}

/// Default location for the Modbus profile file:
/// `~/.config/macterm/modbus-clients.json` (XDG on Linux, `Application
/// Support` on macOS, `AppData` on Windows via the `dirs` crate).
pub fn default_profile_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("macterm")
        .join("modbus-clients.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("macterm-modbus-profile-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("modbus-clients.json")
    }

    fn make_rtu_profile(id: &str, name: &str) -> ModbusDeviceProfile {
        ModbusDeviceProfile {
            id: id.into(),
            name: name.into(),
            config: ModbusClientConfig {
                transport_type: ModbusTransportType::SerialRtu,
                serial_port: "/dev/ttyUSB0".into(),
                serial_config: SerialConfig::default(),
                tcp_host: String::new(),
                tcp_port: 502,
                unit_id: 1,
                timeout_ms: 1000,
                retries: 0,
            },
            poll_interval_ms: 500,
            registers: Vec::new(),
            last_used: None,
        }
    }

    #[test]
    fn test_default_config() {
        let cfg = ModbusClientConfig::default();
        assert_eq!(cfg.transport_type, ModbusTransportType::SerialRtu);
        assert_eq!(cfg.tcp_port, 502);
        assert_eq!(cfg.unit_id, 1);
        assert_eq!(cfg.timeout_ms, 1000);
        assert_eq!(cfg.retries, 0);
    }

    #[test]
    fn test_transport_type_default() {
        assert_eq!(
            ModbusTransportType::default(),
            ModbusTransportType::SerialRtu
        );
    }

    #[test]
    fn test_config_round_trip_json() {
        let cfg = ModbusClientConfig {
            transport_type: ModbusTransportType::Tcp,
            serial_port: String::new(),
            serial_config: SerialConfig::default(),
            tcp_host: "192.168.1.10".into(),
            tcp_port: 10502,
            unit_id: 5,
            timeout_ms: 2500,
            retries: 2,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let decoded: ModbusClientConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, decoded);
    }

    #[test]
    fn test_config_defaults_fill_missing_json_fields() {
        // Minimum document — transport_type only. All other fields default.
        let json = r#"{"transportType":"serialRtu"}"#;
        let cfg: ModbusClientConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.tcp_port, 502);
        assert_eq!(cfg.unit_id, 1);
        assert_eq!(cfg.timeout_ms, 1000);
    }

    #[test]
    fn test_register_annotation_round_trip() {
        let ann = RegisterAnnotation {
            address: 40001,
            label: "Motor Speed (RPM)".into(),
            data_type: RegisterDataType::Int32,
            word_order: WordOrder::LittleEndian,
        };
        let json = serde_json::to_string(&ann).unwrap();
        let decoded: RegisterAnnotation = serde_json::from_str(&json).unwrap();
        assert_eq!(ann, decoded);
    }

    #[test]
    fn test_register_annotation_default_word_order() {
        let json =
            r#"{"address":100,"dataType":"uint16"}"#;
        let ann: RegisterAnnotation = serde_json::from_str(json).unwrap();
        assert_eq!(ann.word_order, WordOrder::BigEndian);
        assert_eq!(ann.label, "");
    }

    #[test]
    fn test_profile_round_trip_json() {
        let mut profile = make_rtu_profile("id1", "PLC #1");
        profile.registers.push(RegisterAnnotation {
            address: 40001,
            label: "Speed".into(),
            data_type: RegisterDataType::Uint16,
            word_order: WordOrder::BigEndian,
        });
        let json = serde_json::to_string(&profile).unwrap();
        let decoded: ModbusDeviceProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(profile, decoded);
    }

    #[test]
    fn test_store_add_and_list() {
        let path = temp_path();
        let mut store = ModbusProfileStore::load(path.clone());
        store.add(make_rtu_profile("id1", "Second"));
        store.add(make_rtu_profile("id2", "First"));

        let list = store.list();
        assert_eq!(list.len(), 2);
        // No timestamps — alphabetical
        assert_eq!(list[0].name, "First");
        assert_eq!(list[1].name, "Second");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_store_update_existing() {
        let path = temp_path();
        let mut store = ModbusProfileStore::load(path.clone());
        store.add(make_rtu_profile("id1", "Original"));
        let mut updated = make_rtu_profile("id1", "Updated");
        updated.config.unit_id = 42;
        store.add(updated);
        assert_eq!(store.list().len(), 1);
        let p = store.get("id1").unwrap();
        assert_eq!(p.name, "Updated");
        assert_eq!(p.config.unit_id, 42);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_store_remove() {
        let path = temp_path();
        let mut store = ModbusProfileStore::load(path.clone());
        store.add(make_rtu_profile("id1", "To Remove"));
        assert!(store.remove("id1"));
        assert!(store.list().is_empty());
        assert!(!store.remove("nonexistent"));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_store_save_and_reload() {
        let path = temp_path();
        {
            let mut store = ModbusProfileStore::load(path.clone());
            let mut profile = make_rtu_profile("id1", "PLC");
            profile.registers.push(RegisterAnnotation {
                address: 100,
                label: "Temperature".into(),
                data_type: RegisterDataType::Int16,
                word_order: WordOrder::BigEndian,
            });
            profile.config.unit_id = 7;
            profile.config.timeout_ms = 2000;
            store.add(profile);
            store.save().unwrap();
        }

        let store = ModbusProfileStore::load(path.clone());
        let p = store.get("id1").unwrap();
        assert_eq!(p.name, "PLC");
        assert_eq!(p.config.unit_id, 7);
        assert_eq!(p.config.timeout_ms, 2000);
        assert_eq!(p.registers.len(), 1);
        assert_eq!(p.registers[0].label, "Temperature");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_store_mark_used_sorts_first() {
        let path = temp_path();
        let mut store = ModbusProfileStore::load(path.clone());
        store.add(make_rtu_profile("old", "Old"));
        store.add(make_rtu_profile("new", "New"));

        assert!(store.mark_used("new"));
        let list = store.list();
        // "new" now has a timestamp, "old" does not — so "new" is first.
        assert_eq!(list[0].id, "new");
        assert_eq!(list[1].id, "old");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_store_load_nonexistent_file() {
        let path = std::env::temp_dir()
            .join(format!("macterm-nonexistent-{}/modbus.json", uuid::Uuid::new_v4()));
        let store = ModbusProfileStore::load(path);
        assert!(store.list().is_empty());
    }

    #[test]
    fn test_store_load_corrupted_file_returns_empty() {
        let path = temp_path();
        fs::write(&path, "not valid json {").unwrap();
        let store = ModbusProfileStore::load(path.clone());
        assert!(store.list().is_empty());

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_default_profile_path_in_macterm_dir() {
        let path = default_profile_path();
        let components: Vec<_> = path.components().collect();
        let as_strs: Vec<&str> = components
            .iter()
            .map(|c| c.as_os_str().to_str().unwrap_or(""))
            .collect();
        assert!(as_strs.contains(&"macterm"), "got: {:?}", path);
        assert!(
            path.file_name().unwrap() == "modbus-clients.json",
            "got: {:?}",
            path
        );
    }
}
