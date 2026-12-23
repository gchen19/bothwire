//! Shared test support for the Modbus serial HIL suites.
//!
//! Included via `mod common;` from each `tests/modbus_serial_hil_*.rs` binary.
//! Cargo only treats top-level `tests/*.rs` files as test targets, so this
//! subdirectory module is compiled into each suite rather than run on its own.

pub mod hil;
