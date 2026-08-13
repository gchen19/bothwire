//! End-to-end MCP stdio handshake for the `binate-mcp` binary (gh #177).
//!
//! The symptom that opened epic #168 was Claude Code showing
//! `binate ✘ Failed to connect` with **zero tools**. Every other test in the
//! MCP file exercises helper functions; nothing asserted that the binary
//! actually completes an `initialize` round-trip over stdio and then lists its
//! tools. This does, by speaking newline-delimited JSON-RPC to a real child
//! process — no sockets, no app, no hardware.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Ceiling for one request/response round-trip. Generous: a debug-built
/// binary starting cold on a busy CI runner still answers well inside it.
const RPC_TIMEOUT: Duration = Duration::from_secs(20);

/// Newline-delimited JSON-RPC over the child's stdio, read on a worker thread
/// so every wait is deadline-bounded (a wedged server fails the test in
/// seconds instead of hanging CI).
struct McpChild {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl McpChild {
    fn spawn() -> Self {
        // Point the session registry at a throwaway file and the app socket at
        // an address nothing serves: the handshake must not depend on — or
        // disturb — a real Binate on the machine.
        let registry = std::env::temp_dir().join(format!("mcp-stdio-{}.json", std::process::id()));
        let mut child = Command::new(env!("CARGO_BIN_EXE_binate-mcp"))
            .env("BINATE_MCP_REGISTRY", &registry)
            .env(
                "BINATE_MCP_APP_SOCKET",
                std::env::temp_dir()
                    .join(format!("mcp-stdio-no-app-{}.sock", std::process::id()))
                    .to_string_lossy()
                    .to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn binate-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let lines = spawn_line_reader(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, msg: Value) {
        let mut line = msg.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).expect("write");
        self.stdin.flush().expect("flush");
    }

    /// Next JSON message from the server, ignoring anything that isn't a
    /// response to `id` (log lines, notifications).
    fn response(&mut self, id: u64) -> Value {
        let deadline = std::time::Instant::now() + RPC_TIMEOUT;
        loop {
            let remaining = deadline
                .checked_duration_since(std::time::Instant::now())
                .unwrap_or_default();
            let line = self.lines.recv_timeout(remaining).unwrap_or_else(|_| {
                panic!("no response to request {} within {:?}", id, RPC_TIMEOUT)
            });
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if v.get("id").and_then(|i| i.as_u64()) == Some(id) {
                return v;
            }
        }
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_line_reader(stdout: ChildStdout) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    rx
}

/// The full startup handshake plus `tools/list` — the two exchanges an MCP
/// client makes before it can show a single tool.
#[test]
fn mcp_server_completes_initialize_and_lists_every_tool() {
    let mut mcp = McpChild::spawn();

    mcp.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "binate-tests", "version": "0"},
        }
    }));
    let init = mcp.response(1);
    assert!(
        init.get("error").is_none(),
        "initialize failed: {}",
        init["error"]
    );
    let result = &init["result"];
    assert!(
        result["protocolVersion"].as_str().is_some(),
        "no protocolVersion: {}",
        init
    );
    assert!(
        result["capabilities"]["tools"].is_object(),
        "server must advertise the tools capability: {}",
        result["capabilities"]
    );
    assert!(
        result["serverInfo"]["name"].as_str().is_some(),
        "no serverInfo: {}",
        result
    );

    mcp.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    mcp.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}));
    let listed = mcp.response(2);
    assert!(
        listed.get("error").is_none(),
        "tools/list failed: {}",
        listed["error"]
    );
    let tools = listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools array: {}", listed));

    // The "zero tools" symptom, pinned: the count must match the tool methods
    // in binate_mcp.rs. Bump this when adding or removing a `#[tool]`.
    assert_eq!(
        tools.len(),
        34,
        "tool count changed — update this assertion (and the docs) if intentional; names: {:?}",
        tool_names(tools)
    );

    // Duplicate names silently shadow each other in a client's tool list.
    let mut names = tool_names(tools);
    names.sort();
    let unique: std::collections::BTreeSet<_> = names.iter().collect();
    assert_eq!(
        unique.len(),
        names.len(),
        "duplicate tool names: {:?}",
        names
    );

    // Every tool must be usable: agents pick by description and call by schema.
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        assert!(
            tool["description"].as_str().is_some_and(|d| !d.is_empty()),
            "tool {} has no description",
            name
        );
        assert_eq!(
            tool["inputSchema"]["type"], "object",
            "tool {} has no object input schema",
            name
        );
    }

    // Spot-check the entry points the docs and the epic name explicitly.
    for expected in [
        "ports_list",
        "serial_connect",
        "serial_probe",
        "sessions_discover",
        "health",
        "direct_connect",
        "direct_disconnect",
        "follow_hex",
        "router_start",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing tool {}: {:?}",
            expected,
            names
        );
    }
}

fn tool_names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect()
}
