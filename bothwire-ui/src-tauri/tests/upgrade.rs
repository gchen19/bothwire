//! The first start after Binate became Bothwire (gh #368), through the real
//! programs. What the copy itself does is tested in `src/upgrade.rs`.
//!
//! Unix only: on Windows the config directory comes from the system, not from
//! an environment variable, so a test cannot move it.
#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};

const ISOLATION_VARS: [&str; 4] = [
    "BOTHWIRE_CONFIG_DIR",
    "BOTHWIRE_SETTINGS_FILE",
    "BOTHWIRE_MCP_REGISTRY",
    "BOTHWIRE_SOCKET_DIR",
];

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        // Short, because a session socket's path has to fit in `sun_path`.
        Self(
            tempfile::Builder::new()
                .prefix("upg.")
                .tempdir_in("/tmp")
                .unwrap(),
        )
    }

    fn with_binate() -> Self {
        let home = Self::new();
        let old = home.config("binate");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("cli.json"), r#"{"default_baud": 57600}"#).unwrap();
        home
    }

    fn config(&self, name: &str) -> PathBuf {
        let parent = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        self.0.path().join(parent).join(name)
    }

    fn command(&self, bin: &str) -> Command {
        let mut cmd = Command::new(bin);
        cmd.env("HOME", self.0.path())
            .env("XDG_CONFIG_HOME", self.0.path().join(".config"));
        for var in ISOLATION_VARS {
            cmd.env_remove(var);
        }
        cmd
    }

    fn settings_show(&self) -> Command {
        let mut cmd = self.command(env!("CARGO_BIN_EXE_bothwire"));
        cmd.args(["settings", "show"]);
        cmd
    }

    /// Start the MCP server and let it finish: its stdin is empty.
    fn start_mcp(&self) -> Child {
        self.command(env!("CARGO_BIN_EXE_bothwire-mcp"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }
}

fn baud(out: &Output) -> Value {
    let shown: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout must stay JSON ({e}): {out:?}"));
    shown["default_baud"].clone()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn the_cli_brings_binates_settings_over() {
    let home = Home::with_binate();
    let out = home.settings_show().output().unwrap();
    assert_eq!(baud(&out), 57600, "{}", stderr(&out));
    assert!(stderr(&out).contains("Copied your settings"));

    let again = home.settings_show().output().unwrap();
    assert_eq!(baud(&again), 57600);
    assert_eq!(stderr(&again), "", "said once");
}

#[test]
fn the_mcp_server_brings_them_over_before_it_answers() {
    let home = Home::with_binate();
    let out = home.start_mcp().wait_with_output().unwrap();
    assert!(home.config("bothwire").join("cli.json").exists());
    assert!(stderr(&out).contains("Copied your settings"));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "", "stdout is MCP's");
}

#[test]
fn a_fresh_start_is_silent_and_makes_no_directory() {
    let home = Home::new();
    let out = home.settings_show().output().unwrap();
    assert_eq!(baud(&out), Value::Null);
    assert_eq!(stderr(&out), "");
    assert!(!home.config("bothwire").exists());
}

#[test]
fn an_isolating_variable_or_completions_import_nothing() {
    for var in ISOLATION_VARS {
        let home = Home::with_binate();
        let mut cmd = home.settings_show();
        let out = cmd.env(var, home.0.path()).output().unwrap();
        assert_eq!(baud(&out), Value::Null, "{var}");
        assert!(!home.config("bothwire").exists(), "{var}");
    }
    let home = Home::with_binate();
    let mut cmd = home.command(env!("CARGO_BIN_EXE_bothwire"));
    assert!(cmd
        .args(["completions", "bash"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!home.config("bothwire").exists(), "completions");
}

#[test]
fn a_cli_and_an_mcp_server_may_start_together() {
    let home = Home::with_binate();
    let mcps: Vec<Child> = (0..4).map(|_| home.start_mcp()).collect();
    let clis: Vec<Child> = (0..8)
        .map(|_| {
            home.settings_show()
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut said = 0;
    for cli in clis {
        let out = cli.wait_with_output().unwrap();
        assert_eq!(baud(&out), 57600, "{}", stderr(&out));
        said += usize::from(!stderr(&out).is_empty());
    }
    for mcp in mcps {
        let out = mcp.wait_with_output().unwrap();
        said += usize::from(stderr(&out).contains("Copied your settings"));
    }
    assert_eq!(said, 1, "one of them made the copy");
}

#[test]
fn a_failed_copy_starts_with_defaults_and_is_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::with_binate();
    let file = home.config("binate").join("cli.json");
    let chmod = |mode| {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    chmod(0o000);
    if std::fs::read(&file).is_ok() {
        return; // root reads everything; `src/upgrade.rs` covers this case
    }
    let out = home.settings_show().output().unwrap();
    assert!(out.status.success());
    assert_eq!(baud(&out), Value::Null);
    assert!(stderr(&out).contains("could not be copied"));

    // Saving something in the meantime must not pass for a finished upgrade.
    let mut set = home.command(env!("CARGO_BIN_EXE_bothwire"));
    set.args(["settings", "set", "default_baud", "9600"]);
    assert!(set.output().unwrap().status.success());

    chmod(0o600);
    if std::os::unix::net::UnixStream::connect("/tmp/bothwire-app.sock").is_ok() {
        return; // a developer's own app is running, which puts the retry off
    }
    let out = home.settings_show().output().unwrap();
    assert_eq!(baud(&out), 57600, "{}", stderr(&out));
}

/// Call a tool of a new MCP server whose sockets are in `home`.
fn call(home: &Home, tool: &str) -> Value {
    let mut child = home
        .command(env!("CARGO_BIN_EXE_bothwire-mcp"))
        .env("BOTHWIRE_SOCKET_DIR", home.0.path())
        .env("BOTHWIRE_MCP_APP_SOCKET", home.0.path().join("none.sock"))
        .env("BOTHWIRE_MCP_REGISTRY", home.0.path().join("reg.json"))
        .env("BOTHWIRE_MCP_TOOLS", "full")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for msg in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2024-11-05", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": tool, "arguments": {}}}),
    ] {
        writeln!(stdin, "{msg}").unwrap();
    }
    let reply = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .find(|v| v["id"] == 2)
        .expect("an answer");
    let _ = child.kill();
    let _ = child.wait();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn health_and_discovery_mention_a_running_binate() {
    use std::os::unix::net::UnixListener;
    let home = Home::new();
    let path = |name: &str| home.0.path().join(format!("binate-{name}.sock"));
    let live = path("0b111111-0000-4000-8000-000000000001");
    let _listener = UnixListener::bind(&live).unwrap();
    // A crashed build's file, and something that is not a session.
    drop(UnixListener::bind(path("app")).unwrap());
    let _other = UnixListener::bind(path("pair-1-2")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));

    for tool in ["health", "sessions_list"] {
        let report = call(&home, tool);
        assert_eq!(report["old_version"]["sockets"], json!([live]), "{tool}");
        let note = report["old_version"]["note"].as_str().unwrap();
        assert!(note.contains("quit the Binate app"), "{note}");
    }
    assert!(
        path("app").exists(),
        "another program's file is not ours to reap"
    );

    let quiet = Home::new();
    assert!(call(&quiet, "health").get("old_version").is_none());
}
