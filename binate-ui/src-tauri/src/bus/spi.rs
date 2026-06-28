//! SPI master abstraction — trait definition + config.
//!
//! Concrete implementations backed by FTDI MPSSE are **DEFERRED** (see
//! [`crate::bus`] module docs). The trait + default helpers here are usable
//! today against any [`BusMaster`] implementation (e.g. test mocks).

use super::{BusError, BusMaster, BusTransferRequest, TransferKind};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// SPI bus parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpiConfig {
    /// Clock frequency in Hz.
    pub clock_hz: u32,
    /// SPI mode 0..=3 (CPOL/CPHA combinations).
    pub mode: u8,
    /// Bit order: `true` = MSB first (the common case), `false` = LSB first.
    pub msb_first: bool,
}

impl Default for SpiConfig {
    fn default() -> Self {
        Self {
            clock_hz: 1_000_000,
            mode: 0,
            msb_first: true,
        }
    }
}

/// An SPI bus master.
///
/// Extends [`BusMaster`] with SPI-specific configuration and a full-duplex
/// convenience built on the generic [`BusMaster::transfer`] entry point.
/// Concrete FTDI MPSSE impls are **DEFERRED** (issue #28, Phase 7).
pub trait SpiMaster: BusMaster {
    /// Current SPI configuration.
    fn config(&self) -> SpiConfig;

    /// Reconfigure clock/mode/bit-order on the open device.
    fn reconfigure(&mut self, config: SpiConfig) -> Result<(), BusError>;

    /// Full-duplex transfer: clock `tx` out and return the bytes clocked in
    /// (same length as `tx`).
    fn transfer_duplex(&mut self, tx: &[u8], timeout: Duration) -> Result<Vec<u8>, BusError> {
        let req = BusTransferRequest {
            kind: TransferKind::SpiDuplex,
            address: 0,
            tx: tx.to_vec(),
            read_len: tx.len(),
        };
        Ok(self.transfer(&req, timeout)?.rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spi_config_defaults() {
        let c = SpiConfig::default();
        assert_eq!(c.clock_hz, 1_000_000);
        assert_eq!(c.mode, 0);
        assert!(c.msb_first);
    }

    #[test]
    fn spi_config_serde_round_trip() {
        let c = SpiConfig {
            clock_hz: 8_000_000,
            mode: 3,
            msb_first: false,
        };
        let json = serde_json::to_string(&c).unwrap();
        let back: SpiConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }
}
