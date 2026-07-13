//! Multi-protocol clocked-bus support (SPI / I²C) — **scaffolding only**.
//!
//! Phase 7 of the roadmap (see `docs/MultiProtocolBuses.md`). This module
//! defines the *transactional* bus-master abstraction that SPI and I²C need.
//!
//! It is deliberately **not** a [`ByteStream`](crate::stream::ByteStream):
//! clocked synchronous buses are master/transfer oriented, not
//! bytes-over-a-wire, so forcing them into the stream model would leak. The
//! shape here mirrors the existing `ModbusTransport` trait
//! (`src/modbus/transport.rs`) — a transactional API plus a single observer
//! seam ([`TransferObserver`]) that re-emits each transfer's bytes into the
//! per-session `HexStore` / `DecoderEngine` / logger, exactly the way
//! `ModbusTransport`'s `FrameObserver` bridges Modbus traffic into those views
//! today. That seam is what lets bus traffic reuse the hex view, decoders, and
//! traffic log without any downstream changes.
//!
//! ## Status
//!
//! This increment lands the trait + type **definitions** plus real USB
//! [`discovery`]. The FTDI MPSSE hardware backends that actually *drive* a bus
//! are **DEFERRED** — they need libftdi/`ftdi-mpsse` plus physical hardware
//! (FT2232H / FT232H) to develop and test:
//!
//! - [`discovery`] — **done:** pure-Rust USB scan for MPSSE-capable FTDI parts
//!   (returns empty when none attached; no hardware needed to enumerate).
//! - [`mpsse`] — libftdi/`ftdi-mpsse` device wrapper (stub, needs hardware)
//! - concrete `SpiMaster` / `I2cMaster` impls backed by MPSSE (needs hardware)
//!
//! See the "Deferred" section of the tracking issue (#28) for the full plan.

pub mod discovery;
pub mod i2c;
pub mod mpsse;
pub mod spi;

pub use discovery::{available_bus_devices, BusDeviceInfo};
pub use i2c::{I2cConfig, I2cMaster};
pub use spi::{SpiConfig, SpiMaster};

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The kind of a single bus transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferKind {
    /// SPI full-duplex: clock `tx` out (MOSI) while clocking the same number
    /// of bytes in (MISO).
    SpiDuplex,
    /// I²C write: START, address+W, `tx` payload, STOP.
    I2cWrite,
    /// I²C read: START, address+R, read `read_len` bytes, STOP.
    I2cRead,
    /// I²C combined: write `tx`, repeated-START, read `read_len` bytes.
    I2cWriteRead,
}

/// A request describing one synchronous transfer on a clocked master bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusTransferRequest {
    pub kind: TransferKind,
    /// I²C 7-bit slave address. Ignored for SPI transfers.
    pub address: u8,
    /// Bytes to clock out (MOSI for SPI; address payload for I²C writes).
    pub tx: Vec<u8>,
    /// Number of bytes to clock in (MISO length for SPI reads; payload length
    /// for I²C reads). Ignored for pure-write transfers.
    pub read_len: usize,
}

/// The result of one completed bus transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusTransfer {
    pub kind: TransferKind,
    /// Bytes clocked out (MOSI for SPI; addr+payload for I²C write).
    pub tx: Vec<u8>,
    /// Bytes clocked in (MISO for SPI; payload for I²C read).
    pub rx: Vec<u8>,
}

/// Observer invoked after each completed transfer.
///
/// Mirrors `modbus::transport::FrameObserver`. A `BusSession` installs one of
/// these to re-emit transfer bytes into the session's `HexStore` /
/// `DecoderEngine` / logger.
pub type TransferObserver = Box<dyn Fn(&BusTransfer) + Send + Sync>;

/// Errors raised by a [`BusMaster`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusError {
    /// The underlying device is not open/connected.
    NotConnected,
    /// The transfer timed out.
    Timeout,
    /// I²C address or data byte was NACK'd by the target.
    Nack,
    /// No matching bus device was found during discovery/open.
    DeviceNotFound(String),
    /// Underlying USB/MPSSE I/O error.
    Io(String),
    /// Operation not supported by this backend (e.g. unimplemented stub).
    Unsupported(&'static str),
}

impl std::fmt::Display for BusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BusError::NotConnected => write!(f, "bus device not connected"),
            BusError::Timeout => write!(f, "bus transfer timed out"),
            BusError::Nack => write!(f, "I²C transfer NACK'd by target"),
            BusError::DeviceNotFound(s) => write!(f, "bus device not found: {s}"),
            BusError::Io(s) => write!(f, "bus I/O error: {s}"),
            BusError::Unsupported(s) => write!(f, "unsupported bus operation: {s}"),
        }
    }
}

impl std::error::Error for BusError {}

/// A transactional master on a clocked synchronous bus (SPI / I²C).
///
/// Mirrors `ModbusTransport`: a single `transfer` entry point plus a
/// connection check and an observer seam. Concrete implementations
/// (FTDI MPSSE) are **DEFERRED** — see the module docs.
pub trait BusMaster: Send {
    /// Execute one synchronous transfer, blocking up to `timeout`.
    fn transfer(
        &mut self,
        req: &BusTransferRequest,
        timeout: Duration,
    ) -> Result<BusTransfer, BusError>;

    /// Whether the underlying device is connected.
    fn is_connected(&self) -> bool;

    /// Install (or clear) the post-transfer observer used to feed the
    /// hex/decoder/traffic views — the same seam `ModbusTransport` uses.
    fn set_on_transfer(&mut self, observer: Option<TransferObserver>);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// In-memory mock master that echoes a canned `rx` and records the last
    /// request — exercises the trait defaults without any hardware.
    struct MockBusMaster {
        connected: bool,
        canned_rx: Vec<u8>,
        last: Option<BusTransferRequest>,
        observer: Option<TransferObserver>,
    }

    impl MockBusMaster {
        fn new(canned_rx: Vec<u8>) -> Self {
            Self {
                connected: true,
                canned_rx,
                last: None,
                observer: None,
            }
        }
    }

    impl BusMaster for MockBusMaster {
        fn transfer(
            &mut self,
            req: &BusTransferRequest,
            _timeout: Duration,
        ) -> Result<BusTransfer, BusError> {
            if !self.connected {
                return Err(BusError::NotConnected);
            }
            self.last = Some(req.clone());
            let rx = match req.kind {
                TransferKind::I2cWrite => Vec::new(),
                _ => self.canned_rx.clone(),
            };
            let transfer = BusTransfer {
                kind: req.kind,
                tx: req.tx.clone(),
                rx,
            };
            if let Some(obs) = &self.observer {
                obs(&transfer);
            }
            Ok(transfer)
        }

        fn is_connected(&self) -> bool {
            self.connected
        }

        fn set_on_transfer(&mut self, observer: Option<TransferObserver>) {
            self.observer = observer;
        }
    }

    impl SpiMaster for MockBusMaster {
        fn config(&self) -> SpiConfig {
            SpiConfig::default()
        }
        fn reconfigure(&mut self, _config: SpiConfig) -> Result<(), BusError> {
            Ok(())
        }
    }

    impl I2cMaster for MockBusMaster {
        fn config(&self) -> I2cConfig {
            I2cConfig::default()
        }
        fn reconfigure(&mut self, _config: I2cConfig) -> Result<(), BusError> {
            Ok(())
        }
    }

    #[test]
    fn spi_duplex_default_returns_rx() {
        let mut m = MockBusMaster::new(vec![0xAA, 0xBB]);
        let rx = m
            .transfer_duplex(&[0x01, 0x02], Duration::from_millis(50))
            .unwrap();
        assert_eq!(rx, vec![0xAA, 0xBB]);
        let last = m.last.unwrap();
        assert_eq!(last.kind, TransferKind::SpiDuplex);
        assert_eq!(last.tx, vec![0x01, 0x02]);
        assert_eq!(last.read_len, 2);
    }

    #[test]
    fn i2c_write_read_defaults() {
        let mut m = MockBusMaster::new(vec![0x42]);

        m.write(0x50, &[0x00, 0x10], Duration::from_millis(50))
            .unwrap();
        assert_eq!(m.last.as_ref().unwrap().kind, TransferKind::I2cWrite);
        assert_eq!(m.last.as_ref().unwrap().address, 0x50);

        let v = m.read(0x50, 1, Duration::from_millis(50)).unwrap();
        assert_eq!(v, vec![0x42]);
        assert_eq!(m.last.as_ref().unwrap().kind, TransferKind::I2cRead);

        let v = m
            .write_read(0x50, &[0x00], 1, Duration::from_millis(50))
            .unwrap();
        assert_eq!(v, vec![0x42]);
        assert_eq!(m.last.as_ref().unwrap().kind, TransferKind::I2cWriteRead);
    }

    #[test]
    fn observer_seam_fires_per_transfer() {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let mut m = MockBusMaster::new(vec![0x01]);
        m.set_on_transfer(Some(Box::new(move |_t| {
            c.fetch_add(1, Ordering::Relaxed);
        })));

        m.read(0x50, 1, Duration::from_millis(10)).unwrap();
        m.read(0x50, 1, Duration::from_millis(10)).unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 2);

        m.set_on_transfer(None);
        m.read(0x50, 1, Duration::from_millis(10)).unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn not_connected_errors() {
        let mut m = MockBusMaster::new(vec![]);
        m.connected = false;
        let err = m.read(0x50, 1, Duration::from_millis(10)).unwrap_err();
        assert_eq!(err, BusError::NotConnected);
    }

    #[test]
    fn bus_error_display() {
        assert_eq!(BusError::Timeout.to_string(), "bus transfer timed out");
        assert_eq!(BusError::Nack.to_string(), "I²C transfer NACK'd by target");
    }
}
