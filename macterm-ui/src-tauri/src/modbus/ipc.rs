//! Types shared between Modbus Tauri commands and the client layer.
//!
//! Kept in its own module so `lib.rs` stays focused on command dispatch.

use crate::modbus::client::{ModbusClient, RegisterDataType, WordOrder};
use crate::modbus::config::ModbusClientConfig;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A live Modbus client session. Paired with a unique id in the app-state
/// map. Holds the client so polling threads can `Arc::clone` it.
pub struct ModbusSessionEntry {
    pub id: String,
    pub name: String,
    pub config: ModbusClientConfig,
    pub client: Arc<ModbusClient>,
}

/// Serialized session summary returned by `modbus_sessions_list`.
#[derive(Debug, Clone, Serialize)]
pub struct ModbusSessionInfo {
    pub id: String,
    pub name: String,
    pub config: ModbusClientConfig,
    pub connected: bool,
    pub polling: bool,
}

impl From<&ModbusSessionEntry> for ModbusSessionInfo {
    fn from(entry: &ModbusSessionEntry) -> Self {
        Self {
            id: entry.id.clone(),
            name: entry.name.clone(),
            config: entry.config.clone(),
            connected: entry.client.is_connected(),
            polling: entry.client.is_polling(),
        }
    }
}

/// A register or coil range to poll at the configured interval.
///
/// `function_code` picks the Modbus read (03/04 for registers, 01/02 for
/// coils). `data_type` + `word_order` are informational — the backend just
/// reads raw u16 values and emits them; the UI formats.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PollTarget {
    pub unit_id: u8,
    pub function_code: u8,
    pub start_address: u16,
    pub quantity: u16,
    #[serde(default)]
    pub data_type: Option<RegisterDataType>,
    #[serde(default)]
    pub word_order: Option<WordOrder>,
    #[serde(default)]
    pub label: Option<String>,
}
