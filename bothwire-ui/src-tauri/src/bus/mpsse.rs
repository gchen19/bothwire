//! FTDI MPSSE device wrapper — **DEFERRED stub** (issue #28, Phase 7).
//!
//! The real implementation will wrap libftdi / the `ftdi-mpsse` (or
//! `ftdi-embedded-hal`) crate to open an FTDI MPSSE channel and expose the
//! SPI/I²C clocking primitives that the concrete
//! [`SpiMaster`](crate::bus::SpiMaster) / [`I2cMaster`](crate::bus::I2cMaster)
//! impls build on. It needs libftdi/libusb plus physical hardware
//! (FT2232H / FT232H) to develop and test, so it is intentionally left as a
//! stub in this scaffolding increment.

use super::BusError;

/// Placeholder for an opened MPSSE channel.
///
/// The real type will hold the libftdi/libusb handle and channel state.
#[derive(Debug)]
pub struct MpsseDevice {
    _private: (),
}

impl MpsseDevice {
    /// Open an FTDI MPSSE channel, optionally selecting by serial number.
    ///
    /// TODO(#28, Phase 7): implement via libftdi/libusb. Until then this
    /// returns [`BusError::Unsupported`] so callers degrade gracefully.
    pub fn open(_serial: Option<&str>) -> Result<Self, BusError> {
        Err(BusError::Unsupported(
            "FTDI MPSSE backend not yet implemented (issue #28, Phase 7)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_is_unsupported_for_now() {
        let err = MpsseDevice::open(None).unwrap_err();
        assert!(matches!(err, BusError::Unsupported(_)));
    }
}
