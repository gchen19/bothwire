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
        Self::spawn_with_profile(None)
    }

    /// `profile` is the `BINATE_MCP_TOOLS` value, or `None` to leave it unset
    /// and exercise the default (gh #261).
    fn spawn_with_profile(profile: Option<&str>) -> Self {
        // Point the session registry at a throwaway file and the app socket at
        // an address nothing serves: the handshake must not depend on — or
        // disturb — a real Binate on the machine.
        let registry = std::env::temp_dir().join(format!("mcp-stdio-{}.json", std::process::id()));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_binate-mcp"));
        // Explicitly cleared when unset, so a `BINATE_MCP_TOOLS` in the
        // developer's own environment cannot change what this asserts.
        match profile {
            Some(p) => cmd.env("BINATE_MCP_TOOLS", p),
            None => cmd.env_remove("BINATE_MCP_TOOLS"),
        };
        let mut child = cmd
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
/// Tools the `core` profile drops (gh #261) — mirrors `EXTENDED_TOOLS` in
/// binate_mcp.rs. Duplicated rather than imported because this is an
/// integration test driving the built binary, with no access to its internals;
/// `full_profile_adds_exactly_the_extended_tools` pins the two together through
/// the wire protocol, which is the contract that actually matters.
const EXTENDED_TOOL_NAMES: &[&str] = &[
    "follow_hex",
    "follow_decoder",
    "follow_traffic",
    "router_start",
    "router_stop",
    "router_pause",
    "router_resume",
    "router_emergency_stop",
    "router_status",
    "router_traffic",
    "router_clear",
];

/// Tools exposed by default. The point of gh #261 is that this number stays
/// small enough that a harness does not defer the server — if it climbs back
/// toward the old 34, the reachability problem is back.
const CORE_TOOL_COUNT: usize = 23;

/// Drive a handshake and return the advertised tool names.
fn list_tools_for(profile: Option<&str>) -> Vec<String> {
    let mut mcp = McpChild::spawn_with_profile(profile);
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
    mcp.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    mcp.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}));
    let listed = mcp.response(2);
    assert!(
        listed.get("error").is_none(),
        "tools/list failed: {}",
        listed["error"]
    );
    tool_names(listed["result"]["tools"].as_array().expect("tools array"))
}

/// `full` is the old surface exactly — nothing lost, nothing invented.
#[test]
fn full_profile_adds_exactly_the_extended_tools() {
    let core: std::collections::BTreeSet<String> = list_tools_for(None).into_iter().collect();
    let full: std::collections::BTreeSet<String> =
        list_tools_for(Some("full")).into_iter().collect();

    assert!(core.is_subset(&full), "core must be a subset of full");
    let added: Vec<String> = full.difference(&core).cloned().collect();
    let mut expected: Vec<String> = EXTENDED_TOOL_NAMES.iter().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(added, expected, "full adds exactly the extended tools");
    assert_eq!(core.len(), CORE_TOOL_COUNT);
}

/// The common workflow has to be reachable without setting anything.
#[test]
fn core_profile_keeps_the_tools_the_common_workflow_needs() {
    let core = list_tools_for(None);
    for name in [
        "ports_list",
        "serial_probe",
        "serial_connect",
        "serial_send",
        "serial_receive",
        "hex_dump",
        "sessions_list",
        "sessions_discover",
        "app_status",
        "health",
    ] {
        assert!(core.contains(&name.to_string()), "core is missing {}", name);
    }
}

/// A typo in an MCP config must not leave the agent with no serial tools.
#[test]
fn an_unknown_profile_falls_back_to_core_rather_than_failing_to_start() {
    assert_eq!(list_tools_for(Some("bogus")).len(), CORE_TOOL_COUNT);
    assert_eq!(list_tools_for(Some("")).len(), CORE_TOOL_COUNT);
}

/// Asking for `full` in any plausible spelling has to actually give `full`.
/// Getting `core` back instead is silent: the tools are simply absent, and the
/// only clue is a stderr line the MCP client may never surface (gh #291).
#[test]
fn a_full_profile_is_recognised_whatever_its_case_or_padding() {
    for raw in ["full", "FULL", "Full", " full "] {
        assert_eq!(
            list_tools_for(Some(raw)).len(),
            CORE_TOOL_COUNT + EXTENDED_TOOL_NAMES.len(),
            "{raw:?} should select the full surface"
        );
    }
}

/// Drive a handshake and return the server's advertised instructions.
fn instructions_for(profile: Option<&str>) -> String {
    let mut mcp = McpChild::spawn_with_profile(profile);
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
    init["result"]["instructions"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Trimming the surface must not read as a missing capability: an agent on the
/// default profile has to be able to find out that the bridge exists.
#[test]
fn core_instructions_disclose_the_hidden_tools_and_the_way_back() {
    let core = instructions_for(None);
    assert!(
        core.contains("BINATE_MCP_TOOLS=full"),
        "core must name the escape hatch: {core}"
    );
    assert!(
        core.contains("router_"),
        "core must name the router set: {core}"
    );
    assert!(
        core.contains("follow_hex"),
        "core must name the follow set: {core}"
    );

    let full = instructions_for(Some("full"));
    assert!(
        !full.contains("BINATE_MCP_TOOLS"),
        "full advertises no trim: {full}"
    );
}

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

    // The "zero tools" symptom, pinned. The default profile is `core`, which
    // omits the router + follow tools (gh #261) — so this is the number an
    // agent actually sees unless BINATE_MCP_TOOLS=full is set.
    assert_eq!(
        tools.len(),
        CORE_TOOL_COUNT,
        "core tool count changed — update this assertion (and the docs) if intentional; names: {:?}",
        tool_names(tools)
    );
    for name in EXTENDED_TOOL_NAMES {
        assert!(
            !tool_names(tools).contains(&name.to_string()),
            "{} is an extended tool and must not appear in the core profile",
            name
        );
    }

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
        // `follow_hex` and `router_start` moved to the full profile (gh #261);
        // `full_profile_adds_exactly_the_extended_tools` covers them.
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
