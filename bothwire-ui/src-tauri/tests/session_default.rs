//! Which session a client drives when it names none (gh #357).
//!
//! `bothwire send` once took the first session socket it found, and the MCP
//! write tools whatever session the app had selected, so with two devices open
//! the bytes could reach the one nobody meant. These run the real `bothwire` and
//! `bothwire-mcp` against fake session sockets that record what they are sent.
#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";
const C: &str = "cccccccc-0000-4000-8000-000000000003";

type Received = Arc<Mutex<Vec<Value>>>;

/// Serve newline-delimited JSON on `path`: record each command, answer with
/// `reply` (plus `ok: true`).
fn serve(path: &Path, reply: Value) -> Received {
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

struct World {
    dir: tempfile::TempDir,
    sessions: Vec<(&'static str, Received)>,
}

impl World {
    /// `selected` is what the app answers to `active_session`; `None` means the
    /// app is not running.
    fn new(ids: &[&'static str], selected: Option<Value>) -> Self {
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

    fn command(&self, bin: &str) -> Command {
        let mut cmd = Command::new(bin);
        cmd.env("BOTHWIRE_SOCKET_DIR", self.dir.path())
            .env(
                "BOTHWIRE_MCP_APP_SOCKET",
                self.dir.path().join("bothwire-app.sock"),
            )
            .env("BOTHWIRE_MCP_REGISTRY", self.dir.path().join("reg.json"))
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path());
        cmd
    }

    fn cli_send(&self, extra: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_bothwire"))
            .args(["send", "reboot"])
            .args(extra)
            .output()
            .expect("run bothwire")
    }

    /// One `tools/call` against a fresh `bothwire-mcp`; its text content.
    fn mcp_call(&self, tool: &str, args: Value) -> String {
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

    /// The sessions that were sent something, liveness pings aside.
    fn written_to(&self) -> Vec<&'static str> {
        self.sessions
            .iter()
            .filter(|(_, got)| got.lock().unwrap().iter().any(|c| c["cmd"] != "ping"))
            .map(|(id, _)| *id)
            .collect()
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn cli_send_goes_to_the_session_the_app_has_selected() {
    // Each in turn, so "the first socket" cannot pass by luck.
    for selected in [A, B, C] {
        let world = World::new(&[A, B, C], Some(json!(selected)));
        let out = world.cli_send(&[]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [selected]);
    }
}

#[test]
fn cli_send_refuses_when_the_selected_session_has_no_socket() {
    let world = World::new(&[A], Some(json!(B)));
    let out = world.cli_send(&[]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Local Shell"), "{}", stderr(&out));
    assert!(world.written_to().is_empty());
}

#[test]
fn cli_send_without_a_selection_needs_exactly_one_session() {
    for selected in [Some(Value::Null), None] {
        let world = World::new(&[A], selected.clone());
        let out = world.cli_send(&[]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [A]);

        let world = World::new(&[A, B], selected);
        let out = world.cli_send(&[]);
        assert!(!out.status.success());
        let err = stderr(&out);
        assert!(err.contains(A) && err.contains(B), "{err}");
        assert!(err.contains("--session"), "{err}");
        assert!(world.written_to().is_empty());

        let out = world.cli_send(&["--session", B]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [B]);
    }
}

#[test]
fn mcp_writes_without_an_id_need_exactly_one_session() {
    let writes = [
        ("serial_send", json!({"data": "reboot"})),
        ("send_break", json!({})),
        ("modem_set", json!({"signal": "dtr", "enabled": false})),
    ];
    for (tool, args) in writes {
        // The user is on A. The agent must not drive it by leaving out an id.
        let world = World::new(&[A, B], Some(json!(A)));
        let err = world.mcp_call(tool, args.clone());
        assert!(err.contains(A) && err.contains(B), "{tool}: {err}");
        assert!(err.contains("/dev/fake-b"), "{tool}: {err}");
        assert!(world.written_to().is_empty(), "{tool} wrote anyway");

        let mut named = args.clone();
        named["session_id"] = json!(B);
        world.mcp_call(tool, named);
        assert_eq!(world.written_to(), [B], "{tool}");

        // One session, app not running: nothing to be unsure about.
        let world = World::new(&[A], None);
        world.mcp_call(tool, args);
        assert_eq!(world.written_to(), [A], "{tool}");
    }
}
