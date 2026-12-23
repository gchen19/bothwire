//! Auto-reconnect backoff policy, shared by the GUI session poller and the
//! `bothwire direct` CLI loop (gh #183).
//!
//! Only the *policy* lives here. The two callers do genuinely different things
//! on success — the GUI swaps the reopened port into the live session registry
//! and restarts the reader; the CLI replaces its own holder — so the loops stay
//! where their side effects are, and this module keeps the part that must not
//! drift between them.
//!
//! That is two things: *when* to try again (the backoff) and *where* (gh #302).
//! A device that re-enumerates does not necessarily come back under its old
//! node name, and another device may have taken it, so the path to reopen is
//! resolved per attempt from the device's USB identity rather than assumed.
//!
//! The schedule matches the legacy SwiftUI app: `min(2^(attempt-1), 10)`
//! seconds, so 1, 2, 4, 8, then 10 forever. Fast enough that a USB
//! re-enumeration is picked up almost immediately, slow enough that a device
//! left unplugged overnight isn't hammered.

use std::sync::Mutex;
use std::time::Duration;

use crate::serial::PortInfo;

/// Longest a single wait between attempts may be.
pub const MAX_BACKOFF: Duration = Duration::from_secs(10);

/// How long to wait *before* the given attempt. `attempt` is 1-based; anything
/// lower is treated as the first attempt rather than panicking, since it comes
/// from a running counter.
pub fn backoff_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(16); // 2^16 s already clamps
    let secs = 1u64 << exponent;
    Duration::from_secs(secs).min(MAX_BACKOFF)
}

/// What makes a USB serial device *that* device, independent of the node name
/// the kernel happens to give it (gh #302).
///
/// A path is not an identity. `/dev/ttyACM1` is "the second free CDC-ACM minor
/// at the moment of enumeration": reset the board while anything still has the
/// old node open and it comes back as `/dev/ttyACM2`, and a loop that keeps
/// reopening `ttyACM1` waits for a device that is sitting right there under
/// another name. VID/PID plus serial number survive that.
///
/// Only built when the device reports a serial number — without one, two
/// identical adapters are indistinguishable and guessing between them would
/// reconnect a session to the wrong hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortIdentity {
    pub vendor_id: String,
    pub product_id: String,
    pub serial_number: String,
}

impl PortIdentity {
    fn from_port(port: &PortInfo) -> Option<Self> {
        let serial_number = port.serial_number.clone().filter(|s| !s.is_empty())?;
        Some(Self {
            vendor_id: port.vendor_id.clone()?,
            product_id: port.product_id.clone()?,
            serial_number,
        })
    }
}

/// The identity of whatever is at `path` in `ports`, if it has one. Take this
/// while the device is attached — once it has dropped there is nothing to read.
pub fn identity_of(path: &str, ports: &[PortInfo]) -> Option<PortIdentity> {
    ports
        .iter()
        .find(|p| p.path == path)
        .and_then(PortIdentity::from_port)
}

/// Which half of a macOS port pair `path` names: `/dev/cu.*` (call-out) or
/// `/dev/tty.*` (dial-in). `None` everywhere else.
fn macos_node_kind(path: &str) -> Option<&'static str> {
    ["/dev/cu.", "/dev/tty."]
        .into_iter()
        .find(|prefix| path.starts_with(prefix))
}

/// Which path a reconnect should open, given what is attached right now.
/// `None` means "nothing yet": skip this attempt and look again later.
///
/// With no identity to go by, that is always the original path. With one, the
/// answer is only ever a port that carries it. The original path wins if the
/// device is on it; otherwise the device is followed when exactly **one** port
/// matches. Whatever else sits on the original path is somebody else's board,
/// so it is never opened: names are handed out in order of arrival, and two
/// boards that reset together can swap them.
///
/// Several matches on new paths are the channels of a multi-port adapter (an
/// FT4232 exposes four ports under one serial number). Picking one would be a
/// guess, so that waits for the original path too.
///
/// macOS lists every device twice, as `/dev/cu.X` and `/dev/tty.X`. That is one
/// device, not two candidates, so only the half that was open is considered.
pub fn resolve_reopen_path(
    original: &str,
    identity: Option<&PortIdentity>,
    ports: &[PortInfo],
) -> Option<String> {
    let Some(identity) = identity else {
        return Some(original.to_string());
    };
    let matches: Vec<&PortInfo> = ports
        .iter()
        .filter(|p| macos_node_kind(&p.path) == macos_node_kind(original))
        .filter(|p| PortIdentity::from_port(p).as_ref() == Some(identity))
        .collect();
    if matches.iter().any(|p| p.path == original) {
        return Some(original.to_string());
    }
    match matches.as_slice() {
        [only] => Some(only.path.clone()),
        _ => None,
    }
}

/// [`identity_of`] against the ports attached right now. `None` on a failed
/// scan as well: no identity just means "reconnect by path".
pub fn current_identity(path: &str) -> Option<PortIdentity> {
    let ports = crate::serial::available_ports().ok()?;
    identity_of(path, &ports)
}

/// [`resolve_reopen_path`] against the ports attached right now. Skips the scan
/// entirely when there is no identity to look for. A failed scan is `None`:
/// it leaves no way to tell whose device is on the original path.
pub fn reopen_path(original: &str, identity: Option<&PortIdentity>) -> Option<String> {
    if identity.is_none() {
        return Some(original.to_string());
    }
    let ports = crate::serial::available_ports().ok()?;
    resolve_reopen_path(original, identity, &ports)
}

/// What a session remembers about its port's comings and goings (gh #360).
#[derive(Default)]
pub struct PortLink {
    /// Read while the device is attached; see [`PortIdentity`].
    pub identity: Mutex<Option<PortIdentity>>,
    /// Held for the length of one reopen, so the retry loop and the Reconnect
    /// button can't both open the port.
    pub reopening: Mutex<()>,
    times: Mutex<LinkTimes>,
}

/// When the port last went and last came back, in ms since the epoch.
/// `returned_at` is `None` for as long as the port is gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkTimes {
    pub lost_at: Option<u64>,
    pub returned_at: Option<u64>,
}

impl PortLink {
    pub fn times(&self) -> LinkTimes {
        *self.times.lock().unwrap()
    }

    /// Record that the port has gone. False if that was already known.
    pub fn mark_lost(&self, now_ms: u64) -> bool {
        let mut times = self.times.lock().unwrap();
        if times.lost_at.is_some() && times.returned_at.is_none() {
            return false;
        }
        *times = LinkTimes {
            lost_at: Some(now_ms),
            returned_at: None,
        };
        true
    }

    pub fn mark_returned(&self, now_ms: u64) {
        self.times.lock().unwrap().returned_at = Some(now_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backoff_doubles_then_caps() {
        assert_eq!(backoff_delay(1), Duration::from_secs(1));
        assert_eq!(backoff_delay(2), Duration::from_secs(2));
        assert_eq!(backoff_delay(3), Duration::from_secs(4));
        assert_eq!(backoff_delay(4), Duration::from_secs(8));
        // Capped from here on.
        assert_eq!(backoff_delay(5), MAX_BACKOFF);
        assert_eq!(backoff_delay(6), MAX_BACKOFF);
    }

    /// A device left unplugged runs the counter up indefinitely; the shift must
    /// not overflow and the delay must stay capped.
    #[test]
    fn test_backoff_saturates_for_large_attempts() {
        assert_eq!(backoff_delay(100), MAX_BACKOFF);
        assert_eq!(backoff_delay(u32::MAX), MAX_BACKOFF);
    }

    /// The counter is 1-based, but never trust a running counter not to be 0.
    #[test]
    fn test_backoff_treats_zero_as_first_attempt() {
        assert_eq!(backoff_delay(0), Duration::from_secs(1));
    }

    fn usb(path: &str, vid: &str, pid: &str, serial: Option<&str>) -> PortInfo {
        PortInfo {
            path: path.to_string(),
            description: None,
            manufacturer: None,
            vendor_id: Some(vid.to_string()),
            product_id: Some(pid.to_string()),
            serial_number: serial.map(str::to_string),
            port_type: "usb".to_string(),
        }
    }

    fn zephyr() -> PortIdentity {
        PortIdentity {
            vendor_id: "2fe3".into(),
            product_id: "0004".into(),
            serial_number: "00C0FFEE".into(),
        }
    }

    #[test]
    fn test_identity_needs_a_serial_number() {
        let ports = vec![
            usb("/dev/ttyACM1", "2fe3", "0004", Some("00C0FFEE")),
            usb("/dev/ttyUSB0", "0403", "6001", None),
            usb("/dev/ttyUSB1", "0403", "6001", Some("")),
        ];
        assert_eq!(identity_of("/dev/ttyACM1", &ports), Some(zephyr()));
        assert_eq!(identity_of("/dev/ttyUSB0", &ports), None);
        assert_eq!(identity_of("/dev/ttyUSB1", &ports), None);
        assert_eq!(identity_of("/dev/ttyNOPE", &ports), None);
    }

    /// The case from the issue: the board reset while its old node was still
    /// open, so it came back one minor higher.
    #[test]
    fn test_follows_a_device_that_came_back_under_a_new_name() {
        let ports = vec![
            usb("/dev/ttyACM0", "1366", "1024", Some("000000000001")),
            usb("/dev/ttyACM2", "2fe3", "0004", Some("00C0FFEE")),
        ];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &ports),
            Some("/dev/ttyACM2".to_string())
        );
    }

    #[test]
    fn test_keeps_the_original_path_when_the_device_is_back_on_it() {
        let ports = vec![usb("/dev/ttyACM1", "2fe3", "0004", Some("00C0FFEE"))];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &ports),
            Some("/dev/ttyACM1".to_string())
        );
    }

    /// While the device is gone there is nothing to open: not the old path, and
    /// not another device that happens to be attached.
    #[test]
    fn test_waits_while_the_device_is_absent() {
        let ports = vec![usb("/dev/ttyACM0", "1366", "1024", Some("000000000001"))];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &ports),
            None
        );
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &[]),
            None
        );
    }

    /// Two boards reset together and the other one came back first, taking our
    /// name. Ours is not attached yet; opening the path would put the session
    /// on somebody else's board. The same goes for a port that reports no
    /// serial number: it cannot be shown to be ours.
    #[test]
    fn test_never_opens_a_stranger_on_the_original_path() {
        for stranger in [Some("000000000001"), None] {
            let ports = vec![usb("/dev/ttyACM1", "1366", "1024", stranger)];
            assert_eq!(
                resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &ports),
                None
            );
        }
        // Same model, different unit.
        let twin = vec![usb("/dev/ttyACM1", "2fe3", "0004", Some("OTHER"))];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &twin),
            None
        );
    }

    /// macOS lists each device as a cu/tty pair. Counting both made every
    /// device look ambiguous, so none was ever followed.
    #[test]
    fn test_a_macos_cu_tty_pair_is_one_device() {
        let ports = vec![
            usb("/dev/cu.usbmodem1103", "2fe3", "0004", Some("00C0FFEE")),
            usb("/dev/tty.usbmodem1103", "2fe3", "0004", Some("00C0FFEE")),
        ];
        assert_eq!(
            resolve_reopen_path("/dev/cu.usbmodem1101", Some(&zephyr()), &ports),
            Some("/dev/cu.usbmodem1103".to_string())
        );
        assert_eq!(
            resolve_reopen_path("/dev/tty.usbmodem1101", Some(&zephyr()), &ports),
            Some("/dev/tty.usbmodem1103".to_string())
        );
        // Two devices are still two devices.
        let mut quad = ports.clone();
        quad.push(usb(
            "/dev/cu.usbmodem1105",
            "2fe3",
            "0004",
            Some("00C0FFEE"),
        ));
        assert_eq!(
            resolve_reopen_path("/dev/cu.usbmodem1101", Some(&zephyr()), &quad),
            None
        );
    }

    /// Another device took the old name. The path alone would reconnect the
    /// session to the wrong hardware; the identity says where ours went.
    #[test]
    fn test_does_not_mistake_a_different_device_on_the_original_path() {
        let ports = vec![
            usb("/dev/ttyACM1", "1366", "1024", Some("000000000001")),
            usb("/dev/ttyACM2", "2fe3", "0004", Some("00C0FFEE")),
        ];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", Some(&zephyr()), &ports),
            Some("/dev/ttyACM2".to_string())
        );
    }

    /// Four channels, one serial number: no way to tell which was ours, so only
    /// the original path will do.
    #[test]
    fn test_ambiguous_identity_waits_for_the_original_path() {
        let quad = PortIdentity {
            vendor_id: "0403".into(),
            product_id: "6011".into(),
            serial_number: "FT123".into(),
        };
        let ports = vec![
            usb("/dev/ttyUSB5", "0403", "6011", Some("FT123")),
            usb("/dev/ttyUSB6", "0403", "6011", Some("FT123")),
        ];
        assert_eq!(
            resolve_reopen_path("/dev/ttyUSB1", Some(&quad), &ports),
            None
        );
        // …but a channel that is back on its own name is still recognised.
        assert_eq!(
            resolve_reopen_path("/dev/ttyUSB5", Some(&quad), &ports),
            Some("/dev/ttyUSB5".to_string())
        );
    }

    #[test]
    fn test_no_identity_means_reopen_by_path() {
        let ports = vec![usb("/dev/ttyACM2", "2fe3", "0004", Some("00C0FFEE"))];
        assert_eq!(
            resolve_reopen_path("/dev/ttyACM1", None, &ports),
            Some("/dev/ttyACM1".to_string())
        );
        assert_eq!(
            reopen_path("/dev/ttyACM1", None),
            Some("/dev/ttyACM1".to_string())
        );
    }

    #[test]
    fn test_link_times_track_one_drop_at_a_time() {
        let link = PortLink::default();
        assert_eq!(link.times(), LinkTimes::default());
        assert!(link.mark_lost(10));
        assert!(!link.mark_lost(20), "still the same drop");
        assert_eq!(link.times().lost_at, Some(10));
        link.mark_returned(30);
        assert_eq!(link.times().returned_at, Some(30));
        assert!(link.mark_lost(40), "a new drop");
        assert_eq!(
            link.times(),
            LinkTimes {
                lost_at: Some(40),
                returned_at: None
            }
        );
    }
}
