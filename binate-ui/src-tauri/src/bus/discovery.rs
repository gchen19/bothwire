//! Bus-device discovery (issue #28, Phase 7).
//!
//! FTDI MPSSE devices in SPI/I²C mode do **not** enumerate as serial ports,
//! so `serial::available_ports` cannot see them. They are raw USB devices,
//! discovered by scanning the USB bus for FTDI's vendor id and the product ids
//! of MPSSE-capable parts. This is the parallel to `available_ports` that backs
//! the `list_bus_devices` Tauri command and the connection sheet's
//! "Bus (SPI/I²C)" tab.
//!
//! Enumeration itself needs no special hardware: with no adapter attached the
//! scan simply returns an empty list. Actually *opening* and driving a device
//! (the MPSSE backend, [`super::mpsse`]) is what still needs hardware and is
//! deferred — see the module docs.

use super::BusError;
use serde::{Deserialize, Serialize};

/// USB vendor id assigned to FTDI (Future Technology Devices International).
const FTDI_VID: u16 = 0x0403;

/// Information about a discovered MPSSE-capable bus device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusDeviceInfo {
    /// Stable identifier (FTDI serial if exposed, else a USB bus/address path).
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

/// Map an FTDI product id to its MPSSE channel count.
///
/// Returns `None` for FTDI parts without MPSSE (e.g. FT232R plain UART) and for
/// unknown product ids, so non-MPSSE FTDI dongles (a bare USB-serial cable) are
/// correctly *excluded* from the bus-device list. Pure function — unit-tested
/// without hardware.
fn ftdi_mpsse_channels(product_id: u16) -> Option<u8> {
    match product_id {
        0x6010 => Some(2), // FT2232H / FT2232D — 2 channels (MPSSE on A/B)
        0x6011 => Some(4), // FT4232H — 4 channels (MPSSE on A/B)
        0x6014 => Some(1), // FT232H — single channel
        0x6048 => Some(4), // FT4232HA
        _ => None,         // FT232R/FT230X/etc. (no MPSSE) or unknown
    }
}

/// Build a [`BusDeviceInfo`] from raw USB descriptor fields **iff** the device is
/// an MPSSE-capable FTDI part; otherwise `None`.
///
/// Pure (no I/O), so the VID/PID filtering and field mapping are unit-tested
/// without any USB hardware. `bus_addr` is a fallback identifier used when the
/// device does not expose a serial number.
fn classify_ftdi(
    vendor_id: u16,
    product_id: u16,
    serial_number: Option<String>,
    product: Option<String>,
    bus_addr: String,
) -> Option<BusDeviceInfo> {
    if vendor_id != FTDI_VID {
        return None;
    }
    let channels = ftdi_mpsse_channels(product_id)?;
    let id = serial_number.clone().unwrap_or(bus_addr);
    Some(BusDeviceInfo {
        id,
        description: product,
        vendor_id: format!("{vendor_id:04x}"),
        product_id: format!("{product_id:04x}"),
        serial_number,
        channels,
    })
}

/// Enumerate attached FTDI MPSSE-capable bus devices.
///
/// Scans the USB bus (via the pure-Rust `nusb` crate — no libusb/system deps)
/// and returns one [`BusDeviceInfo`] per MPSSE-capable FTDI adapter. Non-MPSSE
/// FTDI parts and all other vendors are filtered out. Returns an empty list
/// when no adapter is attached, so callers degrade gracefully.
pub fn available_bus_devices() -> Result<Vec<BusDeviceInfo>, BusError> {
    let devices = nusb::list_devices().map_err(|e| BusError::Io(e.to_string()))?;
    let mut out = Vec::new();
    for d in devices {
        let bus_addr = format!("usb:{:03}:{:03}", d.bus_number(), d.device_address());
        if let Some(info) = classify_ftdi(
            d.vendor_id(),
            d.product_id(),
            d.serial_number().map(str::to_string),
            d.product_string().map(str::to_string),
            bus_addr,
        ) {
            out.push(info);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpsse_channel_map() {
        assert_eq!(ftdi_mpsse_channels(0x6010), Some(2)); // FT2232H
        assert_eq!(ftdi_mpsse_channels(0x6011), Some(4)); // FT4232H
        assert_eq!(ftdi_mpsse_channels(0x6014), Some(1)); // FT232H
        assert_eq!(ftdi_mpsse_channels(0x6048), Some(4)); // FT4232HA
        assert_eq!(ftdi_mpsse_channels(0x6001), None); // FT232R (no MPSSE)
        assert_eq!(ftdi_mpsse_channels(0x0000), None); // unknown
    }

    #[test]
    fn classify_rejects_non_ftdi_vendor() {
        // A CP2102 (Silicon Labs) or any non-FTDI device is not a bus device.
        assert!(classify_ftdi(0x10c4, 0xea60, None, None, "usb:001:002".into()).is_none());
    }

    #[test]
    fn classify_rejects_non_mpsse_ftdi() {
        // A plain FT232R USB-serial cable is FTDI but has no MPSSE.
        assert!(classify_ftdi(
            FTDI_VID,
            0x6001,
            Some("A50285BI".into()),
            Some("FT232R USB UART".into()),
            "usb:001:003".into(),
        )
        .is_none());
    }

    #[test]
    fn classify_accepts_ft2232h_with_serial() {
        let info = classify_ftdi(
            FTDI_VID,
            0x6010,
            Some("FT2ABCDE".into()),
            Some("FT2232H MiniModule".into()),
            "usb:001:004".into(),
        )
        .expect("FT2232H should classify as a bus device");
        assert_eq!(info.id, "FT2ABCDE"); // serial preferred as id
        assert_eq!(info.vendor_id, "0403");
        assert_eq!(info.product_id, "6010");
        assert_eq!(info.channels, 2);
        assert_eq!(info.description.as_deref(), Some("FT2232H MiniModule"));
    }

    #[test]
    fn classify_falls_back_to_bus_addr_without_serial() {
        let info = classify_ftdi(FTDI_VID, 0x6014, None, None, "usb:002:007".into())
            .expect("FT232H should classify");
        assert_eq!(info.id, "usb:002:007"); // no serial → bus/address fallback
        assert_eq!(info.channels, 1);
        assert!(info.serial_number.is_none());
    }

    #[test]
    fn discovery_runs_without_hardware() {
        // The scan must not error on a machine with no FTDI adapter (CI); it
        // just returns whatever MPSSE devices happen to be attached (usually
        // none). We only assert it doesn't error and every result is MPSSE.
        let devices = available_bus_devices().expect("USB enumeration should not error");
        for d in devices {
            assert!(d.channels >= 1, "listed device must have >=1 MPSSE channel");
            assert_eq!(d.vendor_id, "0403", "only FTDI devices are listed");
        }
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
