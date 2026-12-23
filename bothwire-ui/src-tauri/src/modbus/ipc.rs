//! Types shared between Modbus Tauri commands and the client layer.
//!
//! Kept in its own module so `lib.rs` stays focused on command dispatch.

use crate::modbus::client::{ModbusClient, ModbusFrameLogEntry, RegisterDataType, WordOrder};
use crate::modbus::config::ModbusClientConfig;
use crate::modbus::server::ModbusTcpServer;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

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

// ===========================================================================
// Modbus server (simulator) IPC types
// ===========================================================================

/// Configuration for starting a Modbus TCP server (simulator).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModbusServerConfig {
    /// Interface to bind to. Defaults to loopback for safety.
    #[serde(default = "default_bind_host")]
    pub bind_host: String,
    /// TCP port to listen on. 0 asks the OS for a free port.
    #[serde(default = "default_bind_port")]
    pub bind_port: u16,
}

impl Default for ModbusServerConfig {
    fn default() -> Self {
        Self {
            bind_host: default_bind_host(),
            bind_port: default_bind_port(),
        }
    }
}

fn default_bind_host() -> String {
    "127.0.0.1".to_string()
}

fn default_bind_port() -> u16 {
    502
}

/// Which of the four Modbus data stores a get/set targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModbusRegisterKind {
    /// Holding registers — read/write 16-bit words (FC03/06/10).
    Holding,
    /// Input registers — read-only 16-bit words (FC04).
    Input,
    /// Coils — read/write 1-bit (FC01/05/0F).
    Coil,
    /// Discrete inputs — read-only 1-bit (FC02).
    Discrete,
}

/// A live Modbus server (simulator) session. Holds the running TCP server and
/// a frame log populated by the server's request/response observer.
pub struct ModbusServerEntry {
    pub id: String,
    pub name: String,
    pub config: ModbusServerConfig,
    pub server: ModbusTcpServer,
    /// Captured request/response frames (bounded ring buffer).
    pub frame_log: Arc<Mutex<VecDeque<ModbusFrameLogEntry>>>,
}

/// Serialized server summary returned by `modbus_server_status`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModbusServerInfo {
    pub id: String,
    pub name: String,
    /// Actually-bound address, e.g. `127.0.0.1:502`.
    pub bind_address: String,
    pub connection_count: u64,
    pub request_count: u64,
    pub running: bool,
}

impl From<&ModbusServerEntry> for ModbusServerInfo {
    fn from(entry: &ModbusServerEntry) -> Self {
        Self {
            id: entry.id.clone(),
            name: entry.name.clone(),
            bind_address: entry.server.local_addr().to_string(),
            connection_count: entry.server.connection_count(),
            request_count: entry.server.request_count(),
            running: entry.server.is_running(),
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
