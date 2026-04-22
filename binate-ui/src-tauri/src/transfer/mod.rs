//! File transfer protocol implementations: XMODEM, YMODEM, ZMODEM.
//!
//! All protocols operate on byte streams via send/receive callbacks,
//! making them testable without hardware.

pub mod crc;
pub mod xmodem;
pub mod ymodem;
pub mod zmodem;

use serde::{Deserialize, Serialize};

/// Transfer protocol variant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferProtocol {
    #[default]
    Xmodem,
    Ymodem,
    Zmodem,
}

/// Transfer direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferDirection {
    #[default]
    Send,
    Receive,
}

/// Transfer state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "message")]
pub enum TransferState {
    #[default]
    Idle,
    InProgress,
    Complete,
    Failed(String),
    Cancelled,
}

/// Progress information for an active transfer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TransferProgress {
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub state: TransferState,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub block_number: u32,
    pub total_blocks: Option<u32>,
    pub file_name: Option<String>,
}

impl TransferProgress {
    /// Create an idle progress with no transfer in progress.
    pub fn idle() -> Self {
        Self {
            protocol: TransferProtocol::Xmodem,
            direction: TransferDirection::Send,
            state: TransferState::Idle,
            bytes_transferred: 0,
            total_bytes: None,
            block_number: 0,
            total_blocks: None,
            file_name: None,
        }
    }
}
