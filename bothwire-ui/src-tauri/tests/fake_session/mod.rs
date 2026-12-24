//! Fake sessions, and the real `bothwire` and `bothwire-mcp` run against them.
//!
//! Each fake session is a socket that records what it is sent. No port is
//! needed, so this also works on macOS, where `serialport` can't open a pty.
#![allow(dead_code)] // each suite uses a different subset

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
pub const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";
pub const C: &str = "cccccccc-0000-4000-8000-000000000003";

pub type Received = Arc<Mutex<Vec<Value>>>;

/// Serve newline-delimited JSON on `path`: record each command, answer with
/// `reply` (plus `ok: true`).
pub fn serve(path: &Path, reply: Value) -> Received {
    let listener = UnixListener::bind(path).expect("bind fake socket");
    let received = Received::default();
    let log = received.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, mut reply) = (log.clone(), reply.clone());
            reply["ok"] = json!(true);
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    log.lock()
                        .unwrap()
                        .push(serde_json::from_str(&line).unwrap());
                    if writeln!(out, "{reply}").is_err() {
                        break;
                    }
                }
            });
        }
    });
    received
}

pub struct World {
    pub dir: tempfile::TempDir,
    sessions: Vec<(&'static str, Received)>,
}

impl World {
    /// `selected` is what the app answers to `active_session`; `None` means the
    /// app is not running.
    pub fn new(ids: &[&'static str], selected: Option<Value>) -> Self {
        // Short, under /tmp: a socket path must fit in sun_path.
        let dir = tempfile::Builder::new()
            .prefix("sd.")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = |name: &str| dir.path().join(format!("bothwire-{name}.sock"));
        let sessions = ids
            .iter()
            .map(|id| {
                let info = json!({"port": format!("/dev/fake-{}", &id[..1]), "connected": true, "host": "gui"});
                (*id, serve(&socket(id), info))
            })
            .collect();
        if let Some(id) = selected {
            serve(
                &socket("app"),
                json!({"session_id": id, "session": {"name": "Local Shell"}}),
            );
        }
        Self { dir, sessions }
    }

    pub fn socket(&self, id: &str) -> PathBuf {
        self.dir.path().join(format!("bothwire-{id}.sock"))
    }

    /// Add a background session on `port`: it reports its host and pid, and after
    /// a `shutdown` it is gone `stops_after` later, or stays if that is `None`.
    pub fn add_background(&mut self, id: &'static str, port: &str, stops_after: Option<Duration>) {
        let path = self.socket(id);
        let info = json!({
            "port": port, "baud": 9600, "connected": true, "host": "direct", "pid": 4242,
        });
        let received = serve(&path, info);
        self.sessions.push((id, received.clone()));
        let Some(stops_after) = stops_after else {
            return;
        };
        std::thread::spawn(move || loop {
            if received
                .lock()
                .unwrap()
                .iter()
                .any(|c| c["cmd"] == "shutdown")
            {
                std::thread::sleep(stops_after);
                let _ = std::fs::remove_file(&path);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        });
    }

    pub fn command(&self, bin: &str) -> Command {
        let mut cmd = Command::new(bin);
        cmd.env("BOTHWIRE_SOCKET_DIR", self.dir.path())
            .env(
                "BOTHWIRE_MCP_APP_SOCKET",
                self.dir.path().join("bothwire-app.sock"),
            )
            .env("BOTHWIRE_MCP_REGISTRY", self.dir.path().join("reg.json"))
            .env("BOTHWIRE_MCP_TOOLS", "full")
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path())
            .env_remove("BOTHWIRE_CONFIG_DIR");
        cmd
    }

    /// `bothwire <args>`.
    pub fn cli(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_bothwire"))
            .args(args)
            .output()
            .expect("run bothwire")
    }

    pub fn cli_send(&self, extra: &[&str]) -> Output {
        self.cli(&[&["send", "reboot"], extra].concat())
    }

    /// One `tools/call` against a fresh `bothwire-mcp`; its text content.
    pub fn mcp_call(&self, tool: &str, args: Value) -> String {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_bothwire-mcp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("run bothwire-mcp");
        let mut stdin = child.stdin.take().unwrap();
        for msg in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2024-11-05", "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": tool, "arguments": args}}),
        ] {
            writeln!(stdin, "{msg}").unwrap();
        }
        let answer = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
            .find(|v| v["id"] == 2)
            .expect("an answer");
        drop(stdin);
        let _ = child.wait();
        answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// What session `id` was sent, without the greeting and liveness pings.
    pub fn commands(&self, id: &str) -> Vec<Value> {
        let (_, received) = self.sessions.iter().find(|(i, _)| *i == id).unwrap();
        let mut commands = received.lock().unwrap().clone();
        commands.retain(|c| c["cmd"] != "ping" && c["cmd"] != "client_hello");
        commands
    }

    /// The sessions that were sent something, liveness pings aside.
    pub fn written_to(&self) -> Vec<&'static str> {
        self.sessions
            .iter()
            .filter(|(_, got)| got.lock().unwrap().iter().any(|c| c["cmd"] != "ping"))
            .map(|(id, _)| *id)
            .collect()
    }
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
