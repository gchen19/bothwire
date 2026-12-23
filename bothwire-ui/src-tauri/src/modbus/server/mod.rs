//! Modbus server (simulator) — accepts incoming client connections and
//! responds from an in-memory data table. Lets a real Modbus client be
//! exercised against a known, predictable responder without real hardware.
//!
//! Structure:
//!   * `data_table` — in-memory hr/ir/co/di stores, address space 0..=0xFFFF
//!   * `dispatcher` — transport-agnostic PDU handler (request → response),
//!     covers FC01-06 and FC0F/FC10 with spec-compliant exceptions
//!   * `tcp_server` — MBAP TCP listener wiring the above two together

pub mod data_table;
pub mod dispatcher;
pub mod frame_log;
pub mod tcp_server;

pub use data_table::DataTable;
pub use dispatcher::{
    dispatch_pdu, EXC_ILLEGAL_DATA_ADDRESS, EXC_ILLEGAL_DATA_VALUE, EXC_ILLEGAL_FUNCTION,
};
pub use frame_log::mbap_frame_to_log_entry;
pub use tcp_server::{FrameObserver, ModbusTcpServer, ObservedDirection, RequestObserver};
