//! Spawn `e2e/fake-device.py` from a `cargo test` suite (gh #314).
//!
//! Include it with `#[path = "fake_device/mod.rs"] mod fake_device;` (or plain
//! `mod fake_device;` from a top-level `tests/*.rs`). It lives in a
//! subdirectory so Cargo doesn't build it as a test target of its own, and
//! outside `tests/common/` so the Modbus HIL suites that include that module
//! don't compile it as dead code.
//!
//! The device is Python, stdlib only, and the suites that use it are Linux-only
//! anyway: `serialport` can't open a macOS pty (see `direct_lifecycle.rs`).
#![allow(dead_code)] // each suite uses a different subset

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

/// A running fake device. Killed, and its link and control socket removed, on drop.
pub struct FakeDevice {
    child: Child,
    _dir: tempfile::TempDir,
    /// The stable path a client opens (a symlink to the pty slave).
    pub link: String,
    /// The `<link>.ctl` control socket.
    pub control_path: String,
    /// The effective profile the device reported in its `READY` line.
    pub profile: Value,
}

fn script_path() -> PathBuf {
    // CARGO_MANIFEST_DIR is bothwire-ui/src-tauri.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("e2e")
        .join("fake-device.py")
}

impl FakeDevice {
    /// Start a device with extra `fake-device.py` arguments, e.g.
    /// `&["--seed", "3", "--no-echo"]`, and wait for it to be ready.
    pub fn spawn(args: &[&str]) -> FakeDevice {
        // Short path: the control socket's address must fit in sun_path (~108 bytes).
        let dir = tempfile::Builder::new()
            .prefix("fdev.")
            .tempdir_in("/tmp")
            .expect("tempdir for the fake device");
        let link = dir.path().join("dev").to_string_lossy().into_owned();
        let mut child = Command::new("python3")
            .arg("-I")
            .arg(script_path())
            .arg(&link)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("python3 is needed for the fake device");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read the device's READY line");
        let ready = line
            .strip_prefix("READY ")
            .unwrap_or_else(|| panic!("fake device did not start: {line:?}"));
        let info: Value = serde_json::from_str(ready.trim()).expect("READY json");
        FakeDevice {
            child,
            _dir: dir,
            control_path: info["control"].as_str().unwrap().to_string(),
            profile: info["profile"].clone(),
            link,
        }
    }

    /// Send one control command (`reset`, `hang`, `break`, `unplug`, `replug`,
    /// `xoff`, `xon`, `oracle`, `state`, ...) and return the device's JSON answer.
    pub fn control(&self, cmd: &str) -> Value {
        self.request(json!({ "cmd": cmd }))
    }

    /// Send a control request with arguments, e.g.
    /// `json!({"cmd": "rx_raw", "clear": true})`.
    pub fn request(&self, req: Value) -> Value {
        let mut stream = UnixStream::connect(&self.control_path)
            .unwrap_or_else(|e| panic!("connect control socket {}: {e}", self.control_path));
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set timeout");
        writeln!(stream, "{}", req).expect("write control request");
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .expect("read control answer");
        serde_json::from_str(&line).expect("control answer json")
    }

    /// The device's seeded facts (firmware version, devices, sensors, token).
    pub fn facts(&self) -> Value {
        self.control("state")["facts"].clone()
    }

    /// The device's `state`: profile, facts, flash CRC, byte counters
    /// (`rx_bytes`, `tx_bytes`), flow-control state (`xoff`, `rx_while_xoff`).
    pub fn state(&self) -> Value {
        self.control("state")
    }

    /// Every byte the device has received on the wire, before its shell saw
    /// them; `clear` empties the capture after reading it.
    pub fn rx_raw(&self, clear: bool) -> Vec<u8> {
        let resp = self.request(json!({ "cmd": "rx_raw", "clear": clear }));
        let hex = resp["hex"].as_str().expect("rx_raw hex");
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("rx_raw hex digit"))
            .collect()
    }

    /// Every oracle event so far.
    pub fn events(&self) -> Vec<Value> {
        self.control("oracle")["events"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Oracle events of one kind (`cmd`, `rx_line`, `reset`, `flash_write`, ...).
    pub fn events_of(&self, kind: &str) -> Vec<Value> {
        self.events()
            .into_iter()
            .filter(|e| e["event"] == kind)
            .collect()
    }

    /// The device's prompt string.
    pub fn prompt(&self) -> String {
        self.profile["prompt"]
            .as_str()
            .unwrap_or("uart:~$ ")
            .to_string()
    }
}

impl Drop for FakeDevice {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
