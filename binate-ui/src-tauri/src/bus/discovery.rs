//! Bus-device discovery — **DEFERRED stub** (issue #28, Phase 7).
//!
//! FTDI MPSSE devices in SPI/I²C mode do **not** enumerate as serial ports,
//! so `serial::available_ports` cannot see them. They are raw USB devices
//! enumerated via libusb by FTDI VID/PID. This is the parallel to
//! `available_ports` that will back a `bus_devices_list` Tauri command and the
//! connection sheet's "Bus (SPI/I²C)" tab.

use super::BusError;
use serde::{Deserialize, Serialize};

/// Information about a discovered MPSSE-capable bus device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusDeviceInfo {
    /// Stable identifier (FTDI serial, or libusb bus/address).
    pub id: String,
    /// Human-readable product description.
    pub description: Option<String>,
    /// USB vendor id, hex string (e.g. "0403" for FTDI).
    pub vendor_id: String,
    /// USB product id, hex string (e.g. "6010" for FT2232H).
    pub product_id: String,
    /// Device serial number, if exposed.
    pub serial_number: Option<String>,
    /// Number of independent MPSSE channels (FT2232H = 2, FT232H = 1).
    pub channels: u8,
}

/// Enumerate attached FTDI MPSSE-capable bus devices.
///
/// TODO(#28, Phase 7): implement via a libusb FTDI VID/PID scan. Until the
/// MPSSE backend lands this returns an empty list, so a future
/// `bus_devices_list` command degrades gracefully (no devices) rather than
/// erroring.
pub fn available_bus_devices() -> Result<Vec<BusDeviceInfo>, BusError> {
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_is_empty_for_now() {
        assert!(available_bus_devices().unwrap().is_empty());
    }

    #[test]
    fn bus_device_info_serde_round_trip() {
        let d = BusDeviceInfo {
            id: "FT2232H-ABC".into(),
            description: Some("FT2232H MiniModule".into()),
            vendor_id: "0403".into(),
            product_id: "6010".into(),
            serial_number: Some("ABC123".into()),
            channels: 2,
        };
        let json = serde_json::to_string(&d).unwrap();
        let back: BusDeviceInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(d, back);
    }
}
