//! The Rust side of the fake device (gh #314): the spawn helper works, and a
//! `serialport` client — the crate Bothwire's sessions use — can hold a real
//! conversation with the device through its link.
//!
//! Linux-only, like the suites that will build on it: `serialport` can't open
//! a macOS pty (see `direct_lifecycle.rs`).
#![cfg(target_os = "linux")]

mod fake_device;

use std::io::Write;
use std::time::{Duration, Instant};

use fake_device::FakeDevice;

fn read_until(port: &mut dyn serialport::SerialPort, marker: &[u8]) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    while Instant::now() < deadline {
        match port.read(&mut chunk) {
            Ok(n) if n > 0 => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(marker.len()).any(|w| w == marker) {
                    return buf;
                }
            }
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!(
        "timed out waiting for {:?}; got {:?}",
        String::from_utf8_lossy(marker),
        String::from_utf8_lossy(&buf)
    );
}

#[test]
fn a_serialport_client_talks_to_the_fake_device_and_the_oracle_records_it() {
    let dev = FakeDevice::spawn(&["--seed", "4", "--no-echo", "--baud", "115200"]);
    let facts = dev.facts();
    let mut port = serialport::new(&dev.link, 115_200)
        .timeout(Duration::from_millis(50))
        .open()
        .expect("open the fake device's link");

    port.write_all(b"version\r\n").unwrap();
    let out = read_until(port.as_mut(), dev.prompt().as_bytes());
    let expected = format!("fw {}", facts["fw_version"].as_str().unwrap());
    assert!(
        String::from_utf8_lossy(&out).contains(&expected),
        "expected {expected:?} in {:?}",
        String::from_utf8_lossy(&out)
    );

    let cmds: Vec<String> = dev
        .events_of("cmd")
        .iter()
        .map(|e| e["cmd"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(cmds, vec!["version".to_string()]);
}

#[test]
fn control_reset_reaches_a_serialport_client_as_a_boot_log() {
    let dev = FakeDevice::spawn(&["--no-echo"]);
    let mut port = serialport::new(&dev.link, 115_200)
        .timeout(Duration::from_millis(50))
        .open()
        .expect("open the fake device's link");
    assert_eq!(dev.control("reset")["ok"], true);
    let out = read_until(port.as_mut(), b"app: shell ready");
    assert!(String::from_utf8_lossy(&out).contains("*** Booting Zephyr OS build"));
    assert_eq!(dev.events_of("reset").len(), 1);
}
