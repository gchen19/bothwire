//! A headless `bothwire direct` session driven over its script socket (gh #315).
//!
//! Include it with `mod session_client;` from a top-level `tests/*.rs`. Like
//! `fake_device/`, it lives in a subdirectory so Cargo doesn't build it as a
//! test target of its own.
//!
//! Each [`Session`] runs the real `bothwire` binary with its own
//! `BOTHWIRE_SOCKET_DIR`, so parallel tests never see each other's sockets (or a
//! developer's running app: the app probe misses, and `--standalone` makes that
//! explicit), and talks to it over the same per-session socket JSON protocol the
//! CLI, the MCP and Python scripts use.
#![allow(dead_code)] // each suite uses a different subset

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// A running `bothwire direct --background` session and one socket connection
/// to it. The process is stopped (SIGTERM, then SIGKILL) on drop.
pub struct Session {
    child: Child,
    sock_dir: tempfile::TempDir,
    pub id: String,
    pub socket_path: String,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Session {
    /// `bothwire direct <port> --baud 115200 --background --standalone <extra>`.
    pub fn start(port: &str, extra: &[&str]) -> Session {
        Self::start_with_env(port, extra, &[])
    }

    /// [`Self::start`] with extra environment variables.
    pub fn start_with_env(port: &str, extra: &[&str], env: &[(&str, &str)]) -> Session {
        Self::spawn(port, extra, env, Stdio::inherit())
    }

    /// [`Self::start`], with nobody reading the session's stderr: the pipe is
    /// closed, as it is once the MCP that spawned a session exits.
    pub fn start_with_closed_stderr(port: &str, extra: &[&str]) -> Session {
        Self::spawn(port, extra, &[], Stdio::piped())
    }

    fn spawn(port: &str, extra: &[&str], env: &[(&str, &str)], stderr: Stdio) -> Session {
        // Short: `{dir}/bothwire-{uuid}.sock` must fit in sun_path (~108 bytes).
        let sock_dir = tempfile::Builder::new()
            .prefix("bsk.")
            .tempdir_in("/tmp")
            .expect("socket tempdir");
        let mut child = Command::new(env!("CARGO_BIN_EXE_bothwire"))
            .args([
                "direct",
                port,
                "--baud",
                "115200",
                "--background",
                "--standalone",
            ])
            .args(extra)
            .env("BOTHWIRE_SOCKET_DIR", sock_dir.path())
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .expect("spawn bothwire direct");
        drop(child.stderr.take());

        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut id = None;
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(v) = line.strip_prefix("Session:") {
                    id = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("Socket:") {
                    let _ = tx.send((id.take().unwrap_or_default(), v.trim().to_string()));
                    return;
                }
            }
        });
        let (id, socket_path) = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(v) => v,
            Err(_) => {
                let _ = child.kill();
                panic!("bothwire direct {port} never announced its session");
            }
        };

        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            match UnixStream::connect(&socket_path) {
                Ok(s) => break s,
                Err(e) if Instant::now() < deadline => {
                    let _ = e;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("connect {socket_path}: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("socket timeout");
        let writer = stream.try_clone().expect("clone socket");
        Session {
            child,
            sock_dir,
            id,
            socket_path,
            reader: BufReader::new(stream),
            writer,
        }
    }

    /// The `BOTHWIRE_SOCKET_DIR` this session lives in, for running other
    /// `bothwire` commands against it.
    pub fn socket_dir(&self) -> &std::path::Path {
        self.sock_dir.path()
    }

    /// How the process exited, waiting up to `timeout` for it to.
    pub fn exit_status(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.child.try_wait().expect("try_wait");
            if status.is_some() || Instant::now() >= deadline {
                return status;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One request, one JSON answer.
    pub fn call(&mut self, req: Value) -> Value {
        writeln!(self.writer, "{req}").expect("write request");
        let mut line = String::new();
        self.reader
            .read_line(&mut line)
            .unwrap_or_else(|e| panic!("no answer to {req}: {e}"));
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad answer {line:?}: {e}"))
    }

    fn call_ok(&mut self, req: Value) -> Value {
        let resp = self.call(req.clone());
        assert_eq!(resp["ok"], true, "{req} failed: {resp}");
        resp
    }

    pub fn send(&mut self, text: &str) -> Value {
        self.call(json!({"cmd": "send", "data": text}))
    }

    pub fn send_ok(&mut self, text: &str) {
        self.call_ok(json!({"cmd": "send", "data": text}));
    }

    pub fn send_hex(&mut self, bytes: &[u8]) -> Value {
        self.call(json!({"cmd": "send_hex", "data": hex_spaced(bytes)}))
    }

    /// `wait_for`, asserting it matched; returns the buffer snapshot.
    pub fn wait_for(&mut self, pattern: &str, timeout_s: f64) -> String {
        let resp = self.call(json!({"cmd": "wait_for", "pattern": pattern, "timeout": timeout_s}));
        assert_eq!(
            resp["ok"],
            true,
            "wait_for {pattern:?} failed: {}",
            truncate(&resp.to_string())
        );
        resp["buffer"].as_str().unwrap_or_default().to_string()
    }

    /// `wait_for_regex`, asserting it matched; returns the matched text.
    pub fn wait_for_regex(&mut self, pattern: &str, timeout_s: f64) -> String {
        let resp = self.call(json!({
            "cmd": "wait_for_regex", "pattern": pattern, "timeout": timeout_s
        }));
        assert_eq!(
            resp["ok"],
            true,
            "wait_for_regex {pattern:?} failed: {}",
            truncate(&resp.to_string())
        );
        resp["match"].as_str().unwrap_or_default().to_string()
    }

    pub fn get_buffer(&mut self, clear: bool) -> String {
        let resp = self.call_ok(json!({"cmd": "get_buffer", "clear": clear}));
        resp["buffer"].as_str().unwrap_or_default().to_string()
    }

    pub fn session_info(&mut self) -> Value {
        self.call_ok(json!({"cmd": "session_info"}))
    }

    pub fn hex_clear(&mut self) {
        self.call_ok(json!({"cmd": "hex_clear"}));
    }

    /// The hex view's bytes in one direction (`"RX"` or `"TX"`), concatenated.
    pub fn hex_bytes(&mut self, direction: &str) -> Vec<u8> {
        let resp = self.call_ok(json!({"cmd": "hex_dump"}));
        let mut out = Vec::new();
        for e in resp["entries"].as_array().expect("entries") {
            if e["direction"] != direction {
                continue;
            }
            for tok in e["hex"].as_str().unwrap().split_whitespace() {
                out.push(u8::from_str_radix(tok, 16).expect("hex_dump digit"));
            }
        }
        out
    }

    /// Wait until `session_info.connected` is `want`.
    pub fn wait_connected(&mut self, want: bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.session_info()["connected"] == want {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: plain syscall against a child we own.
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `"00 01 FF"` — the form `send_hex` takes.
pub fn hex_spaced(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn truncate(s: &str) -> String {
    if s.len() <= 600 {
        s.to_string()
    } else {
        let mut end = 600;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}… ({} bytes)", &s[..end], s.len())
    }
}

/// Index of `needle` in `hay`, if present.
pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// SHA-256 (FIPS 180-4), so the suite can check bytes against the fake
/// device's oracle hashes without a new dependency.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex_lower(&sha256(data))
}

/// The bytes `fake-device.py`'s `hexdump <n>` sends for a seed: SHA-256 of
/// `hexdump:{seed}:{counter}`, concatenated and cut to length.
pub fn fake_hexdump_bytes(seed: u64, length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length + 32);
    let mut counter = 0u64;
    while out.len() < length {
        out.extend_from_slice(&sha256(format!("hexdump:{seed}:{counter}").as_bytes()));
        counter += 1;
    }
    out.truncate(length);
    out
}
