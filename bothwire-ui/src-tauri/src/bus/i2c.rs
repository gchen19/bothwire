//! I²C master abstraction — trait definition + config.
//!
//! Concrete implementations backed by FTDI MPSSE are **DEFERRED** (see
//! [`crate::bus`] module docs). The trait + default helpers here are usable
//! today against any [`BusMaster`] implementation (e.g. test mocks).

use super::{BusError, BusMaster, BusTransferRequest, TransferKind};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// I²C bus parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct I2cConfig {
    /// Clock frequency in Hz (e.g. 100_000 standard, 400_000 fast mode).
    pub clock_hz: u32,
    /// `true` for 10-bit addressing, `false` for the common 7-bit addressing.
    pub address_10bit: bool,
}

impl Default for I2cConfig {
    fn default() -> Self {
        Self {
            clock_hz: 100_000,
            address_10bit: false,
        }
    }
}

/// An I²C bus master.
///
/// Extends [`BusMaster`] with I²C-specific configuration and
/// write/read/write-read conveniences built on the generic
/// [`BusMaster::transfer`] entry point. Concrete FTDI MPSSE impls are
/// **DEFERRED** (issue #28, Phase 7).
pub trait I2cMaster: BusMaster {
    /// Current I²C configuration.
    fn config(&self) -> I2cConfig;

    /// Reconfigure clock/addressing on the open device.
    fn reconfigure(&mut self, config: I2cConfig) -> Result<(), BusError>;

    /// Write `data` to the 7-bit `address`.
    fn write(&mut self, address: u8, data: &[u8], timeout: Duration) -> Result<(), BusError> {
        let req = BusTransferRequest {
            kind: TransferKind::I2cWrite,
            address,
            tx: data.to_vec(),
            read_len: 0,
        };
        self.transfer(&req, timeout)?;
        Ok(())
    }

    /// Read `len` bytes from the 7-bit `address`.
    fn read(&mut self, address: u8, len: usize, timeout: Duration) -> Result<Vec<u8>, BusError> {
        let req = BusTransferRequest {
            kind: TransferKind::I2cRead,
            address,
            tx: Vec::new(),
            read_len: len,
        };
        Ok(self.transfer(&req, timeout)?.rx)
    }

    /// Combined write-then-read (repeated START): write `write`, then read
    /// `read_len` bytes — the canonical register-read pattern.
    fn write_read(
        &mut self,
        address: u8,
        write: &[u8],
        read_len: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, BusError> {
        let req = BusTransferRequest {
            kind: TransferKind::I2cWriteRead,
            address,
            tx: write.to_vec(),
            read_len,
        };
        Ok(self.transfer(&req, timeout)?.rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i2c_config_defaults() {
        let c = I2cConfig::default();
        assert_eq!(c.clock_hz, 100_000);
        assert!(!c.address_10bit);
    }

    #[test]
    fn i2c_config_serde_round_trip() {
        let c = I2cConfig {
            clock_hz: 400_000,
            address_10bit: true,
        };
        let json = serde_json::to_string(&c).unwrap();
        let back: I2cConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }
}
