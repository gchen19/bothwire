//! End-to-end MCP stdio handshake for the `bothwire-mcp` binary (gh #177).
//!
//! The symptom that opened epic #168 was Claude Code showing
//! `bothwire ✘ Failed to connect` with **zero tools**. Every other test in the
//! MCP file exercises helper functions; nothing asserted that the binary
//! actually completes an `initialize` round-trip over stdio and then lists its
//! tools. This does, by speaking newline-delimited JSON-RPC to a real child
//! process — no sockets, no app, no hardware.
//!
//! It also pins the tool *contract* (gh #316): the input schemas of both
//! profiles (insta snapshots in `tests/snapshots/`), the `core` schema budget
//! #261 chose, the error shape of every bad call, and — on Linux, against the
//! fake device from #314 — the golden agent workflows over real round trips.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Ceiling for one request/response round-trip. Generous: a debug-built
/// binary starting cold on a busy CI runner still answers well inside it.
const RPC_TIMEOUT: Duration = Duration::from_secs(20);

/// Everything a `bothwire-mcp` child could touch outside its own stdio, moved
/// into one throwaway directory per test (gh #316): the headless-session
/// registry, the session sockets (`BOTHWIRE_SOCKET_DIR`, inherited by the
/// `bothwire direct` children it spawns), an app socket nothing serves (so the
/// app reads as "down"), and `HOME`/XDG dirs for anything that resolves a
/// config path. No test here can see — or disturb — a real Bothwire on the
/// machine, and parallel tests can't see each other's sessions. The directory
/// also stops the socket litter #261 found under `/tmp`.
struct McpEnv {
    dir: tempfile::TempDir,
}

impl McpEnv {
    fn new() -> Self {
        // Short, under /tmp on Unix: a session socket's path must fit in
        // sun_path (~104-108 bytes), and $TMPDIR can be long (macOS).
        #[cfg(unix)]
        let dir = tempfile::Builder::new()
            .prefix("mcp.")
            .tempdir_in("/tmp")
            .expect("tempdir for the MCP env");
        #[cfg(not(unix))]
        let dir = tempfile::Builder::new()
            .prefix("mcp.")
            .tempdir()
            .expect("tempdir for the MCP env");
        std::fs::create_dir_all(dir.path().join("home")).expect("home dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn registry(&self) -> PathBuf {
        self.path().join("mcp-sessions.json")
    }

    /// An app-socket address nothing serves, so the app reads as "down".
    fn absent_app_socket(&self) -> String {
        if cfg!(unix) {
            self.path()
                .join("no-app.sock")
                .to_string_lossy()
                .into_owned()
        } else {
            // Named pipes live in one machine-wide namespace, not a directory.
            let tag = self
                .path()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            format!(r"\\.\pipe\bothwire-mcp-test-no-app-{tag}")
        }
    }

    fn apply(&self, cmd: &mut Command) {
        let home = self.path().join("home");
        cmd.env("BOTHWIRE_MCP_REGISTRY", self.registry())
            // Unix only; Windows pipes ignore it (see `ipc::socket_path`).
            .env("BOTHWIRE_SOCKET_DIR", self.path())
            .env("BOTHWIRE_MCP_APP_SOCKET", self.absent_app_socket())
            .env("BOTHWIRE_BIN", env!("CARGO_BIN_EXE_bothwire"))
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_STATE_HOME", home.join(".local/state"))
            .env("XDG_RUNTIME_DIR", self.path())
            .env_remove("BOTHWIRE_MCP_TIMEOUT_SECS");
    }

    /// Pids of the headless sessions the registry still tracks.
    fn tracked_pids(&self) -> Vec<u32> {
        std::fs::read_to_string(self.registry())
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r["pid"].as_u64().map(|p| p as u32))
            .collect()
    }
}

impl Drop for McpEnv {
    /// `bothwire direct` children outlive the MCP that spawned them by design
    /// (gh #165). A test that fails before its `direct_disconnect` must not
    /// leave one running, so stop whatever the registry still names.
    fn drop(&mut self) {
        #[cfg(unix)]
        for pid in self.tracked_pids() {
            // SAFETY: plain syscall; the pid came from this test's own registry.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

/// Newline-delimited JSON-RPC over the child's stdio, read on a worker thread
/// so every wait is deadline-bounded (a wedged server fails the test in
/// seconds instead of hanging CI).
struct McpChild {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
    /// Responses that arrived while waiting for a different id (pipelined
    /// calls), with their arrival time.
    stash: HashMap<u64, (Value, Instant)>,
    next_id: u64,
    env: McpEnv,
}

/// One `tools/call` answer, with how long it took to arrive.
struct ToolReply {
    raw: Value,
    elapsed: Duration,
}

impl ToolReply {
    /// A JSON-RPC level error (unknown tool, malformed request).
    fn rpc_error(&self) -> Option<&Value> {
        self.raw.get("error")
    }

    /// The MCP `isError` flag on a tool result.
    fn is_error_flag(&self) -> bool {
        self.raw["result"]["isError"] == json!(true)
    }

    /// The concatenated text content of the result.
    fn text(&self) -> String {
        self.raw["result"]["content"]
            .as_array()
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default()
    }

    /// The tool's JSON payload — every bothwire tool answers with one, and
    /// encodes its own failures in it as `{"ok": false, "error": ...}`, with
    /// `isError: true` on the result (gh #329).
    fn json(&self) -> Value {
        serde_json::from_str(&self.text())
            .unwrap_or_else(|e| panic!("tool result is not JSON ({e}): {}", self.raw))
    }

    /// The payload, asserting `ok: true` and no `isError`.
    fn ok(&self) -> Value {
        let v = self.json();
        assert_eq!(v["ok"], json!(true), "expected ok: true, got {v}");
        assert!(!self.is_error_flag(), "ok: true with isError: {}", self.raw);
        v
    }

    /// The payload's error text, asserting `ok: false` and `isError: true`.
    fn err(&self) -> String {
        let v = self.json();
        assert_eq!(v["ok"], json!(false), "expected ok: false, got {v}");
        assert!(
            self.is_error_flag(),
            "a tool failure must set isError: true (gh #329): {}",
            self.raw
        );
        v["error"]
            .as_str()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| panic!("ok: false without an error string: {v}"))
            .to_string()
    }
}

impl McpChild {
    fn spawn() -> Self {
        Self::spawn_with_profile(None)
    }

    /// Replace the server process with a new one in the same environment, as an
    /// MCP client does. Headless sessions outlive the old one.
    #[cfg(target_os = "linux")]
    fn restart(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let env = std::mem::replace(&mut self.env, McpEnv::new());
        *self = Self::handshake(Self::spawn_in(env, None));
    }

    /// `profile` is the `BOTHWIRE_MCP_TOOLS` value, or `None` to leave it unset
    /// and exercise the default (gh #261).
    fn spawn_with_profile(profile: Option<&str>) -> Self {
        Self::spawn_in(McpEnv::new(), profile)
    }

    fn spawn_in(env: McpEnv, profile: Option<&str>) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_bothwire-mcp"));
        env.apply(&mut cmd);
        // Explicitly cleared when unset, so a `BOTHWIRE_MCP_TOOLS` in the
        // developer's own environment cannot change what this asserts.
        match profile {
            Some(p) => cmd.env("BOTHWIRE_MCP_TOOLS", p),
            None => cmd.env_remove("BOTHWIRE_MCP_TOOLS"),
        };
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn bothwire-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let lines = spawn_line_reader(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            lines,
            stash: HashMap::new(),
            next_id: 100,
            env,
        }
    }

    /// Spawn and complete the handshake, ready for `tools/*` requests.
    fn start(profile: Option<&str>) -> Self {
        Self::handshake(Self::spawn_with_profile(profile))
    }

    fn handshake(mut mcp: Self) -> Self {
        mcp.send(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "bothwire-tests", "version": "0"},
            }
        }));
        let init = mcp.response(1);
        assert!(
            init.get("error").is_none(),
            "initialize failed: {}",
            init["error"]
        );
        mcp.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        mcp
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
        self.response_within(id, RPC_TIMEOUT).0
    }

    /// The response to `id` and when it arrived, failing the test if none
    /// comes within `timeout`. Responses to other ids are kept for later.
    fn response_within(&mut self, id: u64, timeout: Duration) -> (Value, Instant) {
        if let Some(hit) = self.stash.remove(&id) {
            return hit;
        }
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_default();
            let line = self
                .lines
                .recv_timeout(remaining)
                .unwrap_or_else(|_| panic!("no response to request {} within {:?}", id, timeout));
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            let now = Instant::now();
            match v.get("id").and_then(|i| i.as_u64()) {
                Some(got) if got == id => return (v, now),
                Some(other) => {
                    self.stash.insert(other, (v, now));
                }
                None => {}
            }
        }
    }

    /// Fire a `tools/call` without waiting; returns its request id.
    fn send_call(&mut self, name: &str, args: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }));
        id
    }

    /// Call a tool and wait (bounded) for its answer.
    fn call_within(&mut self, name: &str, args: Value, timeout: Duration) -> ToolReply {
        let sent = Instant::now();
        let id = self.send_call(name, args);
        let (raw, at) = self.response_within(id, timeout);
        ToolReply {
            raw,
            elapsed: at - sent,
        }
    }

    fn call(&mut self, name: &str, args: Value) -> ToolReply {
        self.call_within(name, args, RPC_TIMEOUT)
    }

    /// `tools/list` for this process's profile.
    fn list_tools(&mut self) -> Vec<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}}));
        let listed = self.response(id);
        assert!(
            listed.get("error").is_none(),
            "tools/list failed: {}",
            listed["error"]
        );
        listed["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools array: {}", listed))
            .clone()
    }

    /// `true` while the server process is still running.
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // `self.env` drops after this, stopping any headless session left behind.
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
/// bothwire_mcp.rs. Duplicated rather than imported because this is an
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
    tool_names(&McpChild::start(profile).list_tools())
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
            "clientInfo": {"name": "bothwire-tests", "version": "0"},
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
        core.contains("BOTHWIRE_MCP_TOOLS=full"),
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
        !full.contains("BOTHWIRE_MCP_TOOLS"),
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
            "clientInfo": {"name": "bothwire-tests", "version": "0"},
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
    // agent actually sees unless BOTHWIRE_MCP_TOOLS=full is set.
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

// ── Tool contract (gh #316) ─────────────────────────────────────────────────
//
// The names above are only half the contract. An agent's prompts and saved
// workflows also depend on each tool's *arguments* (a renamed or retyped field
// silently breaks every one of them), on what a bad call returns, and on the
// size of the advertised schema, which #261 cut so harnesses stop deferring
// the server.

/// `tools/list` for a profile, normalized for a snapshot: tools sorted by name
/// and every object's keys sorted, so the snapshot changes only when the
/// contract does, never with serialization order.
fn normalized_tools(profile: Option<&str>) -> String {
    let mut tools = McpChild::start(profile).list_tools();
    tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let normalized = sort_keys(Value::Array(tools));
    serde_json::to_string_pretty(&normalized).expect("serialize tools")
}

fn sort_keys(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sort_keys(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// The schema an agent sees by default. A deliberate change is reviewed by
/// re-running with `INSTA_UPDATE=always` (or `cargo insta review`) and
/// committing the new snapshot; an accidental one fails here.
#[test]
fn core_profile_tool_schemas_match_the_snapshot() {
    insta::assert_snapshot!("core_tools_list", normalized_tools(None));
}

#[test]
fn full_profile_tool_schemas_match_the_snapshot() {
    insta::assert_snapshot!("full_tools_list", normalized_tools(Some("full")));
}

/// Ceiling on the `core` profile's advertised schema, in characters of the
/// compact JSON `tools` array that `tools/list` returns.
///
/// #261 cut the default surface to `core` so a harness stops deferring the
/// server (a deferred server costs the agent a search round-trip before its
/// first call, while `bash` is always resident). Measured at 10,638 chars when
/// this was written (gh #316) — #261 quoted the same surface as ~11,100 by a
/// whitespace-padded measure. The ceiling leaves room for a small fix, not a
/// new tool: adding one should be a decision, made here.
///
/// Raised from 11,000 for gh #363, at 12,850: annotations on all 23 tools
/// (about 870), and the caps, cursors and how-to-continue text that let a read
/// return 4 KB rather than everything the session ever received. One uncapped
/// reply cost more than the whole schema.
const CORE_SCHEMA_BUDGET_CHARS: usize = 13_000;

#[test]
fn core_profile_schema_stays_within_its_budget() {
    let tools = McpChild::start(None).list_tools();
    let chars = serde_json::to_string(&tools)
        .expect("serialize tools")
        .chars()
        .count();
    assert!(
        chars <= CORE_SCHEMA_BUDGET_CHARS,
        "the core tools/list schema is {chars} chars, over its {CORE_SCHEMA_BUDGET_CHARS}-char \
         budget (10,638 when the budget was set, gh #316). #261 chose `core` to keep the \
         default surface small enough that agent harnesses don't defer the server — move the \
         new surface to the `full` profile, shorten descriptions, or raise the budget \
         deliberately."
    );
}

/// The hints a client decides on (gh #363): the spec has it treat a tool
/// without any as possibly destructive, which made `ports_list` look as risky
/// as `send_break`. The snapshots pin every tool's; this pins the point.
#[test]
fn tools_say_whether_they_only_read() {
    let tools = McpChild::start(Some("full")).list_tools();
    let hint = |name: &str, hint: &str| {
        let tool = tools.iter().find(|t| t["name"] == name);
        tool.unwrap_or_else(|| panic!("no tool {name}"))["annotations"][hint].clone()
    };
    for name in ["ports_list", "serial_receive", "hex_dump", "session_info"] {
        assert_eq!(hint(name, "readOnlyHint"), json!(true), "{name}");
    }
    for name in ["serial_send", "serial_probe", "modem_set", "send_break"] {
        assert_eq!(hint(name, "destructiveHint"), json!(true), "{name}");
        assert_eq!(hint(name, "readOnlyHint"), Value::Null, "{name}");
    }
}

/// Text from a device reaches the agent verbatim, so the server says up front
/// that it is data (gh #363).
#[test]
fn instructions_say_device_output_is_untrusted() {
    for profile in [None, Some("full")] {
        let text = instructions_for(profile);
        assert!(text.contains("untrusted data"), "{profile:?}: {text}");
    }
}

/// A value of the type a JSON-schema property asks for. Only needs to
/// deserialize: every call built from these is broken on purpose in exactly
/// one other argument, so it never reaches a socket or a device.
fn valid_value(prop: &Value) -> Value {
    match primary_type(prop).as_deref() {
        Some("boolean") => json!(true),
        Some("integer") => json!(1),
        Some("number") => json!(1.0),
        Some("array") => json!([]),
        Some("object") => json!({}),
        _ => json!("x"),
    }
}

/// A value of some *other* type than the property asks for.
fn wrong_type_value(prop: &Value) -> Value {
    match primary_type(prop).as_deref() {
        Some("string") => json!(12345),
        Some("boolean") => json!("not-a-boolean"),
        Some("integer") | Some("number") => json!("not-a-number"),
        _ => json!(12345),
    }
}

/// The schema's `type`, ignoring a `null` alternative (`Option<T>`).
fn primary_type(prop: &Value) -> Option<String> {
    match &prop["type"] {
        Value::String(t) => Some(t.clone()),
        Value::Array(ts) => ts
            .iter()
            .filter_map(|t| t.as_str())
            .find(|t| *t != "null")
            .map(String::from),
        _ => None,
    }
}

/// `(tool name, input schema)` for every tool with at least one required
/// argument, across the whole (`full`) surface — read from the server, so a
/// new tool is covered without touching this file.
fn tools_with_required_args(mcp: &mut McpChild) -> Vec<(String, Value)> {
    mcp.list_tools()
        .into_iter()
        .filter(|t| {
            t["inputSchema"]["required"]
                .as_array()
                .is_some_and(|r| !r.is_empty())
        })
        .map(|t| {
            (
                t["name"].as_str().expect("tool name").to_string(),
                t["inputSchema"].clone(),
            )
        })
        .collect()
}

fn required_args(schema: &Value) -> Vec<String> {
    schema["required"]
        .as_array()
        .map(|r| {
            r.iter()
                .filter_map(|a| a.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Valid values for every required argument of `schema`.
fn valid_required_args(schema: &Value) -> serde_json::Map<String, Value> {
    required_args(schema)
        .into_iter()
        .map(|name| {
            let v = valid_value(&schema["properties"][&name]);
            (name, v)
        })
        .collect()
}

/// How long a call with bad arguments may take. Rejecting arguments touches no
/// socket and no device, so this is the "no hang" half of the contract.
const BAD_ARGS_TIMEOUT: Duration = Duration::from_secs(5);

/// The error a bad call returned, asserting it is *structured*: a tool result
/// with `isError: true` and a text message (the MCP spec's tool-execution
/// error, gh #329), or a JSON-RPC error for a protocol-level one. An `ok:
/// false` body without `isError`, an empty or a successful result is not.
fn structured_error(reply: &ToolReply, what: &str) -> String {
    if let Some(err) = reply.rpc_error() {
        let msg = err["message"].as_str().unwrap_or_default().to_string();
        assert!(
            !msg.is_empty(),
            "{what}: JSON-RPC error with no message: {}",
            reply.raw
        );
        return msg;
    }
    let text = reply.text();
    if reply.is_error_flag() {
        assert!(
            !text.is_empty(),
            "{what}: isError with no message: {}",
            reply.raw
        );
        return text;
    }
    panic!(
        "{what}: expected an isError result or a JSON-RPC error, got {}",
        reply.raw
    );
}

/// Every required argument, left out in turn: a structured error naming the
/// argument, promptly, and the server still standing afterwards.
#[test]
fn every_tool_rejects_each_missing_required_argument_by_name() {
    let mut mcp = McpChild::start(Some("full"));
    let tools = tools_with_required_args(&mut mcp);
    assert!(
        tools.len() >= 10,
        "expected the required-arg tools of the full surface, got {:?}",
        tools.iter().map(|t| &t.0).collect::<Vec<_>>()
    );
    let mut cases = 0;
    for (name, schema) in &tools {
        for missing in required_args(schema) {
            let mut args = valid_required_args(schema);
            args.remove(&missing);
            let what = format!("{name} without `{missing}`");
            let reply = mcp.call_within(name, Value::Object(args), BAD_ARGS_TIMEOUT);
            let msg = structured_error(&reply, &what);
            assert!(
                msg.contains(&missing),
                "{what}: the error should name the missing argument, got {msg:?}"
            );
            cases += 1;
        }
    }
    assert!(mcp.alive(), "the server died after {cases} bad calls");
    mcp.call("ports_list", json!({})).ok();
}

/// Every required argument, given the wrong JSON type in turn: a structured
/// error, promptly, and the server still standing afterwards.
#[test]
fn every_tool_rejects_a_wrongly_typed_required_argument() {
    let mut mcp = McpChild::start(Some("full"));
    let tools = tools_with_required_args(&mut mcp);
    let mut cases = 0;
    for (name, schema) in &tools {
        for arg in required_args(schema) {
            let mut args = valid_required_args(schema);
            let bad = wrong_type_value(&schema["properties"][&arg]);
            args.insert(arg.clone(), bad.clone());
            let what = format!("{name} with `{arg}: {bad}`");
            let reply = mcp.call_within(name, Value::Object(args), BAD_ARGS_TIMEOUT);
            let msg = structured_error(&reply, &what);
            assert!(
                msg.contains("invalid type"),
                "{what}: the error should say the type is wrong, got {msg:?}"
            );
            cases += 1;
        }
    }
    assert!(cases > 0);
    assert!(mcp.alive(), "the server died after {cases} bad calls");
    mcp.call("ports_list", json!({})).ok();
}

/// A wrong type should say *which* argument is wrong, as a missing one does
/// (gh #329). serde_json's own message, ``invalid type: integer `12345`,
/// expected a string``, has no field name, so an agent that sent several
/// arguments had to guess which one to fix.
#[test]
fn a_wrongly_typed_argument_is_named_in_the_error() {
    let mut mcp = McpChild::start(Some("full"));
    for (name, schema) in tools_with_required_args(&mut mcp) {
        for arg in required_args(&schema) {
            let mut args = valid_required_args(&schema);
            args.insert(arg.clone(), wrong_type_value(&schema["properties"][&arg]));
            let reply = mcp.call_within(&name, Value::Object(args), BAD_ARGS_TIMEOUT);
            let msg = structured_error(&reply, &name);
            assert!(
                msg.contains(&arg),
                "{name}: the error should name `{arg}`, got {msg:?}"
            );
        }
    }
}

/// An unknown tool is a JSON-RPC error, not a silent empty result.
#[test]
fn an_unknown_tool_is_a_json_rpc_error() {
    let mut mcp = McpChild::start(None);
    // `router_start` exists under `full` only (gh #261).
    for name in ["no_such_tool", "router_start"] {
        let reply = mcp.call_within(name, json!({}), BAD_ARGS_TIMEOUT);
        let err = reply
            .rpc_error()
            .unwrap_or_else(|| panic!("{name}: expected a JSON-RPC error, got {}", reply.raw));
        assert!(
            err["message"].as_str().is_some_and(|m| !m.is_empty()),
            "{name}: {err}"
        );
    }
    assert!(mcp.alive());
}

/// The runtime failures an agent hits most — a session id that names nothing,
/// a port that doesn't exist — answer with the server's own `ok: false`
/// convention and a message that says what to do next, without hanging.
/// No device needed, so this runs on every platform.
#[test]
fn unknown_sessions_and_missing_ports_get_actionable_errors() {
    let mut mcp = McpChild::start(None);
    let ghost = "00000000-0000-4000-8000-000000000316";

    for (tool, args) in [
        ("serial_send", json!({"data": "hi", "session_id": ghost})),
        ("serial_receive", json!({"session_id": ghost})),
        ("session_info", json!({"session_id": ghost})),
        ("hex_dump", json!({"session_id": ghost})),
        ("decoder_list", json!({"session_id": ghost})),
    ] {
        let reply = mcp.call_within(tool, args, BAD_ARGS_TIMEOUT);
        let err = reply.err();
        assert!(
            err.contains("sessions_discover"),
            "{tool} on an unknown session should steer to sessions_discover: {err}"
        );
    }
    for tool in ["session_disconnect", "direct_disconnect"] {
        let reply = mcp.call_within(tool, json!({"session_id": ghost}), BAD_ARGS_TIMEOUT);
        let err = reply.err();
        assert!(
            err.contains("sessions_discover"),
            "{tool} on an unknown session should steer to sessions_discover: {err}"
        );
    }

    // `modem_set` validates `signal` before touching the session.
    let err = mcp
        .call_within(
            "modem_set",
            json!({"signal": "dcd", "enabled": true, "session_id": ghost}),
            BAD_ARGS_TIMEOUT,
        )
        .err();
    assert!(err.contains("Unknown signal 'dcd'"), "{err}");

    // With the app down, the app-level tools still answer (gh #261) — and
    // answer `ok: true`, because the call worked; the app is what's down.
    let status = mcp
        .call_within("app_status", json!({}), BAD_ARGS_TIMEOUT)
        .ok();
    assert_eq!(status["app"]["running"], json!(false), "{status}");
    let listed = mcp
        .call_within("sessions_list", json!({}), BAD_ARGS_TIMEOUT)
        .ok();
    assert_eq!(listed["app_running"], json!(false), "{listed}");

    // No active session to default to, and the app is down: say so.
    let err = mcp
        .call_within("serial_send", json!({"data": "hi"}), BAD_ARGS_TIMEOUT)
        .err();
    assert!(err.contains("isn't running"), "{err}");

    let missing = mcp.env.path().join("no-such-port");
    let missing = missing.to_string_lossy().to_string();
    for tool in ["direct_connect", "serial_probe", "serial_connect"] {
        let reply = mcp.call(tool, json!({"port": missing}));
        let err = reply.err();
        assert!(
            err.contains(&missing),
            "{tool} on a missing port should name it: {err}"
        );
        assert!(
            reply.elapsed < Duration::from_secs(10),
            "{tool} took {:?} to fail",
            reply.elapsed
        );
    }
    assert!(
        mcp.env.tracked_pids().is_empty(),
        "a failed open must not leave a tracked session"
    );
}

// ── Golden workflows against the fake device (gh #316) ──────────────────────
//
// Real round trips: the real `bothwire-mcp`, the real `bothwire direct` children
// it spawns, and `e2e/fake-device.py` (gh #314) on a pty, graded from the
// device's own oracle rather than from what the tools say they saw.
//
// Linux-only: `serialport` can't open a macOS pty (see `direct_lifecycle.rs`).

#[cfg(target_os = "linux")]
mod fake_device;

#[cfg(target_os = "linux")]
mod workflows {
    use super::fake_device::FakeDevice;
    use super::*;

    /// The commands the device's oracle says it ran, in order.
    fn device_cmds(dev: &FakeDevice) -> Vec<String> {
        dev.events_of("cmd")
            .iter()
            .filter_map(|e| e["cmd"].as_str().map(String::from))
            .collect()
    }

    /// `serial_receive` with `wait_for`, asserting it matched.
    fn wait_for(mcp: &mut McpChild, sid: &str, pattern: &str) -> String {
        let v = mcp
            .call(
                "serial_receive",
                json!({"session_id": sid, "wait_for": pattern, "timeout_sec": 5}),
            )
            .json();
        assert_eq!(
            v["ok"],
            json!(true),
            "waiting for {pattern:?} on {sid}: {v}"
        );
        v["buffer"].as_str().unwrap_or_default().to_string()
    }

    fn send(mcp: &mut McpChild, sid: &str, data: &str) {
        mcp.call("serial_send", json!({"session_id": sid, "data": data}))
            .ok();
    }

    fn direct_connect(mcp: &mut McpChild, dev: &FakeDevice) -> String {
        let v = mcp.call("direct_connect", json!({"port": dev.link})).ok();
        v["session_id"].as_str().expect("session_id").to_string()
    }

    fn pid_alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks for existence.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    fn eventually(within: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        cond()
    }

    /// Decode a `hex_dump` row's `"76 65 ...  0D"` hex column.
    fn hex_bytes(hex: &str) -> Vec<u8> {
        hex.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).expect("hex byte"))
            .collect()
    }

    /// Every byte `hex_dump` shows in one direction, in offset order.
    fn hex_stream(dump: &Value, direction: &str) -> String {
        let mut rows: Vec<&Value> = dump["entries"]
            .as_array()
            .expect("hex_dump entries")
            .iter()
            .filter(|e| e["direction"] == direction)
            .collect();
        rows.sort_by_key(|e| e["offset"].as_u64());
        let bytes: Vec<u8> = rows
            .iter()
            .flat_map(|e| hex_bytes(e["hex"].as_str().unwrap_or_default()))
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The path an agent takes from nothing to a decoded protocol message and
    /// back: `ports_list` → `serial_probe` (kept open) → `serial_send` →
    /// `serial_receive`/`wait_for` → `hex_dump` → `decoder_enable` →
    /// `session_disconnect`, with the app down throughout.
    #[test]
    fn the_common_agent_workflow_runs_end_to_end() {
        let dev = FakeDevice::spawn(&["--seed", "7"]);
        let facts = dev.facts();
        let mut mcp = McpChild::start(None);

        let ports = mcp.call("ports_list", json!({})).ok();
        // A pty isn't enumerated as a serial port (no sysfs/udev entry), so
        // this only pins that the entry point answers with the app down.
        assert!(ports["ports"].is_array(), "{ports}");

        let probe = mcp
            .call(
                "serial_probe",
                json!({
                    "port": dev.link,
                    "send": "version\\r\\n",
                    "wait_for": dev.prompt(),
                    "timeout_sec": 5,
                    "keep_open": true,
                }),
            )
            .ok();
        assert_eq!(probe["matched"], json!(true), "{probe}");
        assert_eq!(probe["spawned_headless"], json!(true), "{probe}");
        let fw = format!(
            "fw {} build {}",
            facts["fw_version"].as_str().unwrap(),
            facts["build"].as_str().unwrap()
        );
        assert!(
            probe["data"].as_str().unwrap().contains(&fw),
            "expected {fw:?} in {probe}"
        );
        let sid = probe["session_id"]
            .as_str()
            .expect("keep_open returns the session id")
            .to_string();

        send(&mut mcp, &sid, "sensor get 2\r\n");
        let buffer = wait_for(&mut mcp, &sid, "sensor 2: temp=");
        let expected = facts["sensors"]["2"].as_f64().unwrap();
        let reading = buffer
            .split("sensor 2: temp=")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|n| n.parse::<f64>().ok());
        assert!(
            reading.is_some_and(|r| (r - expected).abs() < 1e-9),
            "sensor 2 should read {expected}, got {reading:?} in {buffer:?}"
        );
        // Everything the session received is still there to read again.
        let plain = mcp
            .call("serial_receive", json!({"session_id": sid, "cursor": 0}))
            .ok();
        let plain = plain["buffer"].as_str().unwrap();
        assert!(plain.contains(&fw), "{plain:?}");
        assert!(plain.contains("sensor 2: temp="), "{plain:?}");

        let dump = mcp.call("hex_dump", json!({"session_id": sid})).ok();
        let tx = hex_stream(&dump, "TX");
        let rx = hex_stream(&dump, "RX");
        assert!(tx.contains("sensor get 2\r\n"), "TX in hex_dump: {tx:?}");
        assert!(rx.contains("sensor 2: temp="), "RX in hex_dump: {rx:?}");
        assert_eq!(dump["tx_bytes"].as_u64(), Some(tx.len() as u64), "{dump}");
        mcp.call("hex_clear", json!({"session_id": sid})).ok();
        let cleared = mcp.call("hex_dump", json!({"session_id": sid})).ok();
        assert_eq!(cleared["entries"], json!([]), "{cleared}");

        let decoders = mcp.call("decoder_list", json!({"session_id": sid})).ok();
        let has_at = decoders["decoders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == "at-commands" && d["enabled"] == json!(false));
        assert!(has_at, "{decoders}");
        mcp.call(
            "decoder_enable",
            json!({"session_id": sid, "decoder_id": "at-commands"}),
        )
        .ok();
        let decoders = mcp.call("decoder_list", json!({"session_id": sid})).ok();
        assert!(
            decoders["decoders"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["id"] == "at-commands" && d["enabled"] == json!(true)),
            "{decoders}"
        );
        let err = mcp
            .call(
                "decoder_enable",
                json!({"session_id": sid, "decoder_id": "no-such-decoder"}),
            )
            .err();
        assert!(err.contains("no-such-decoder"), "{err}");

        send(&mut mcp, &sid, "AT+CSQ\r\n");
        wait_for(&mut mcp, &sid, "AT+CSQ: command not found");
        let mut decoded = Value::Null;
        let found = eventually(Duration::from_secs(3), || {
            decoded = mcp
                .call("decoder_messages", json!({"session_id": sid}))
                .ok();
            decoded["messages"].as_array().is_some_and(|m| {
                m.iter().any(|msg| {
                    msg["summary"]
                        .as_str()
                        .is_some_and(|s| s.contains("AT+CSQ"))
                })
            })
        });
        assert!(found, "no decoded AT+CSQ message: {decoded}");
        mcp.call(
            "decoder_disable",
            json!({"session_id": sid, "decoder_id": "at-commands"}),
        )
        .ok();
        let decoders = mcp.call("decoder_list", json!({"session_id": sid})).ok();
        assert!(
            decoders["decoders"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["id"] == "at-commands" && d["enabled"] == json!(false)),
            "{decoders}"
        );

        let closed = mcp
            .call("session_disconnect", json!({"session_id": sid}))
            .ok();
        assert_eq!(closed["stopped"], json!(true), "{closed}");
        let after = mcp.call("sessions_list", json!({})).ok();
        assert_eq!(after["sessions"], json!([]), "{after}");
        let err = mcp
            .call("serial_send", json!({"session_id": sid, "data": "x"}))
            .err();
        assert!(err.contains("No session is listening"), "{err}");

        assert_eq!(
            device_cmds(&dev),
            vec!["version", "sensor get 2", "AT+CSQ"],
            "the device's own record of what it ran"
        );
    }

    /// `direct_connect` → use → `direct_disconnect`: the child process, its
    /// socket (inside this test's socket dir) and its registry entry all come
    /// and go together.
    #[test]
    fn direct_connect_and_disconnect_manage_the_headless_process() {
        let dev = FakeDevice::spawn(&["--seed", "11"]);
        let facts = dev.facts();
        let mut mcp = McpChild::start(None);

        let opened = mcp
            .call("direct_connect", json!({"port": dev.link, "baud": 115200}))
            .ok();
        let sid = opened["session_id"].as_str().unwrap().to_string();
        let pid = opened["pid"].as_u64().unwrap() as u32;
        let socket = opened["socket"].as_str().unwrap().to_string();
        assert_eq!(opened["port"], json!(dev.link));
        assert!(
            socket.starts_with(mcp.env.path().to_str().unwrap()),
            "the session socket must live in the test's own dir: {socket}"
        );
        assert!(Path::new(&socket).exists(), "{socket} missing");
        assert!(pid_alive(pid));
        assert_eq!(mcp.env.tracked_pids(), vec![pid]);

        let info = mcp.call("session_info", json!({"session_id": sid})).ok();
        assert_eq!(info["host"], json!("direct"), "{info}");
        assert_eq!(info["pid"].as_u64(), Some(pid as u64), "{info}");
        assert_eq!(info["connected"], json!(true), "{info}");

        let found = mcp.call("sessions_discover", json!({})).ok();
        assert!(
            found["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["session_id"] == json!(sid) && s["alive"] == json!(true)),
            "{found}"
        );

        // Hex mode: "token\r\n" as bytes.
        mcp.call(
            "serial_send",
            json!({"session_id": sid, "hex": true, "data": "74 6F 6B 65 6E 0D 0A"}),
        )
        .ok();
        let buffer = wait_for(&mut mcp, &sid, "token: ");
        let token = facts["token"].as_str().unwrap();
        assert!(buffer.contains(token), "token {token} not in {buffer:?}");
        let info = mcp.call("session_info", json!({"session_id": sid})).ok();
        assert_eq!(info["bytes_sent"].as_u64(), Some(7), "{info}");
        assert!(info["bytes_received"].as_u64() > Some(0), "{info}");

        let stopped = mcp
            .call("direct_disconnect", json!({"session_id": sid}))
            .ok();
        assert_eq!(stopped["stopped"], json!(true), "{stopped}");
        assert!(
            eventually(Duration::from_secs(5), || !pid_alive(pid)),
            "bothwire direct (pid {pid}) still running"
        );
        assert!(
            eventually(Duration::from_secs(5), || !Path::new(&socket).exists()),
            "{socket} left behind"
        );
        assert!(mcp.env.tracked_pids().is_empty());

        let again = mcp
            .call("direct_disconnect", json!({"session_id": sid}))
            .err();
        assert!(again.contains("sessions_discover"), "{again}");
        assert_eq!(device_cmds(&dev), vec!["token"]);
    }

    /// A device that reboots under an open session: the boot log reaches the
    /// agent through the ordinary tools, and the session keeps working.
    #[test]
    fn a_device_reset_mid_session_arrives_as_a_boot_log() {
        let dev = FakeDevice::spawn(&["--seed", "5"]);
        let facts = dev.facts();
        let mut mcp = McpChild::start(None);
        let sid = direct_connect(&mut mcp, &dev);

        send(&mut mcp, &sid, "version\r\n");
        wait_for(&mut mcp, &sid, "Zephyr version");

        assert_eq!(dev.control("reset")["ok"], json!(true));
        let buffer = wait_for(&mut mcp, &sid, "app: shell ready");
        let boot = buffer
            .split("*** Booting Zephyr OS build")
            .nth(1)
            .unwrap_or_else(|| panic!("no boot banner in {buffer:?}"));
        let fw = format!(
            "fw {} build {}",
            facts["fw_version"].as_str().unwrap(),
            facts["build"].as_str().unwrap()
        );
        assert!(boot.contains(&fw), "{fw:?} not in the boot log {boot:?}");
        for d in facts["devices"].as_array().unwrap() {
            let line = format!(
                "init: {} {}",
                d["name"].as_str().unwrap(),
                d["status"].as_str().unwrap().to_lowercase()
            );
            assert!(boot.contains(&line), "{line:?} not in the boot log");
        }

        let info = mcp.call("session_info", json!({"session_id": sid})).ok();
        assert_eq!(info["connected"], json!(true), "{info}");
        send(&mut mcp, &sid, "sensor get 5\r\n");
        wait_for(&mut mcp, &sid, "sensor 5: temp=");

        assert_eq!(dev.events_of("reset").len(), 1);
        assert_eq!(device_cmds(&dev), vec!["version", "sensor get 5"]);
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }

    /// A hung device: waiting on it returns a timeout *result* inside the
    /// tool's stated ceiling (`timeout_sec`, plus the documented 5 s
    /// transport grace) rather than hanging the agent — and the same session
    /// works again once the device is unhung.
    #[test]
    fn a_hung_device_times_out_within_the_ceiling_then_recovers() {
        /// The transport grace bothwire_mcp.rs adds past a server-side wait
        /// (`SLOW_COMMAND_GRACE`), which docs/MCP-Server.md promises.
        const GRACE: Duration = Duration::from_secs(5);
        let dev = FakeDevice::spawn(&["--seed", "9"]);
        let facts = dev.facts();
        let mut mcp = McpChild::start(None);
        let sid = direct_connect(&mut mcp, &dev);

        send(&mut mcp, &sid, "version\r\n");
        wait_for(&mut mcp, &sid, "Zephyr version");

        assert_eq!(dev.control("hang")["ok"], json!(true));
        send(&mut mcp, &sid, "token\r\n");
        let timeout_sec = 1.5;
        let reply = mcp.call(
            "serial_receive",
            json!({"session_id": sid, "wait_for": "token: ", "timeout_sec": timeout_sec}),
        );
        let v = reply.json();
        assert_eq!(v["ok"], json!(false), "{v}");
        assert_eq!(v["error"], json!("timeout"), "{v}");
        let wait = Duration::from_secs_f64(timeout_sec);
        assert!(
            reply.elapsed >= wait.mul_f64(0.9),
            "returned after {:?}, before the {wait:?} wait",
            reply.elapsed
        );
        assert!(
            reply.elapsed < wait + GRACE,
            "took {:?}, past the {:?} ceiling",
            reply.elapsed,
            wait + GRACE
        );

        // `serial_probe` reuses the open session and reports the same
        // no-match as a result, not a failure.
        let probe = mcp.call(
            "serial_probe",
            json!({"port": dev.link, "wait_for": "token: ", "timeout_sec": 1}),
        );
        let p = probe.ok();
        assert_eq!(p["reused_existing_session"], json!(true), "{p}");
        assert_eq!(p["matched"], json!(false), "{p}");
        assert!(
            probe.elapsed < Duration::from_secs(1) + GRACE,
            "{:?}",
            probe.elapsed
        );

        assert_eq!(dev.control("break")["ok"], json!(true));
        send(&mut mcp, &sid, "token\r\n");
        let buffer = wait_for(&mut mcp, &sid, "token: ");
        let token = facts["token"].as_str().unwrap();
        assert!(buffer.contains(token), "token {token} not in {buffer:?}");

        assert!(!dev.events_of("hang").is_empty());
        assert!(dev
            .events_of("unhang")
            .iter()
            .any(|e| e["reason"] == "break"));
        // What was typed during the hang was dropped, not queued.
        assert_eq!(device_cmds(&dev), vec!["version", "token"]);
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }

    /// Two sessions on two devices through one server, with calls in flight on
    /// both at once: a long wait on one doesn't block the other, and nothing
    /// crosses between them.
    #[test]
    fn two_concurrent_sessions_stay_independent() {
        let dev_a = FakeDevice::spawn(&["--seed", "1"]);
        let dev_b = FakeDevice::spawn(&["--seed", "2"]);
        let (facts_a, facts_b) = (dev_a.facts(), dev_b.facts());
        assert_ne!(facts_a["token"], facts_b["token"]);
        let mut mcp = McpChild::start(None);
        let sa = direct_connect(&mut mcp, &dev_a);
        let sb = direct_connect(&mut mcp, &dev_b);
        assert_ne!(sa, sb);

        let listed = mcp.call("sessions_list", json!({})).ok();
        let ports: Vec<(String, String)> = listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["session_id"].as_str().unwrap_or_default().to_string(),
                    s["port"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        assert!(
            ports.contains(&(sa.clone(), dev_a.link.clone())),
            "{listed}"
        );
        assert!(
            ports.contains(&(sb.clone(), dev_b.link.clone())),
            "{listed}"
        );

        // Pipelined: a wait on A that can only time out, then a send and a
        // wait on B, all before reading any answer.
        let block = Duration::from_secs(3);
        let started = Instant::now();
        let id_a = mcp.send_call(
            "serial_receive",
            json!({"session_id": sa, "wait_for": "NEVER", "timeout_sec": block.as_secs_f64()}),
        );
        let id_send = mcp.send_call(
            "serial_send",
            json!({"session_id": sb, "data": "token\\r\\n"}),
        );
        let id_b = mcp.send_call(
            "serial_receive",
            json!({"session_id": sb, "wait_for": "token: ", "timeout_sec": 5}),
        );
        let (sent, sent_at) = mcp.response_within(id_send, RPC_TIMEOUT);
        let (b, b_at) = mcp.response_within(id_b, RPC_TIMEOUT);
        let (a, a_at) = mcp.response_within(id_a, RPC_TIMEOUT);
        let payload = |v: &Value| -> Value {
            serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        assert_eq!(payload(&sent)["ok"], json!(true), "{sent}");
        let b = payload(&b);
        assert_eq!(b["ok"], json!(true), "{b}");
        let token_b = facts_b["token"].as_str().unwrap();
        assert!(b["buffer"].as_str().unwrap().contains(token_b), "{b}");
        let a = payload(&a);
        assert_eq!(a["error"], json!("timeout"), "{a}");
        assert!(
            sent_at - started < block && b_at - started < block,
            "B's calls waited behind A's: send at {:?}, wait_for at {:?}",
            sent_at - started,
            b_at - started
        );
        assert!(a_at > b_at, "A's {block:?} wait should finish last");

        send(&mut mcp, &sa, "token\r\n");
        let buffer_a = wait_for(&mut mcp, &sa, "token: ");
        assert!(buffer_a.contains(facts_a["token"].as_str().unwrap()));
        assert!(
            !buffer_a.contains(token_b),
            "B's data reached A: {buffer_a:?}"
        );

        assert_eq!(device_cmds(&dev_a), vec!["token"]);
        assert_eq!(device_cmds(&dev_b), vec!["token"]);
        for sid in [&sa, &sb] {
            mcp.call("direct_disconnect", json!({"session_id": sid}))
                .ok();
        }
        assert_eq!(
            mcp.call("sessions_list", json!({})).ok()["sessions"],
            json!([])
        );
    }

    /// The ordinary shell loop — send a command, wait for the prompt — must
    /// wait for *this* command's prompt (gh #328).
    ///
    /// `wait_for` used to scan the session's whole accumulated receive buffer,
    /// so once one prompt had been seen, every later `wait_for` on the prompt
    /// matched the stale one immediately, before the device had answered.
    #[test]
    fn waiting_for_the_prompt_after_a_send_waits_for_the_new_one() {
        // A device that takes 1 s to answer makes the race deterministic.
        let dev = FakeDevice::spawn(&["--seed", "3", "--response-delay-ms", "1000"]);
        let mut mcp = McpChild::start(None);
        let probe = mcp
            .call(
                "serial_probe",
                json!({
                    "port": dev.link,
                    "send": "version\\r\\n",
                    "wait_for": dev.prompt(),
                    "timeout_sec": 5,
                    "keep_open": true,
                }),
            )
            .ok();
        let sid = probe["session_id"].as_str().unwrap().to_string();

        send(&mut mcp, &sid, "sensor get 2\r\n");
        let buffer = wait_for(&mut mcp, &sid, &dev.prompt());
        assert!(
            buffer.contains("sensor 2: temp="),
            "wait_for returned on the previous prompt, before the answer: {buffer:?}"
        );
        mcp.call("session_disconnect", json!({"session_id": sid}))
            .ok();
    }

    // ── Bounded, exact reads (gh #363) ──────────────────────────────────────

    /// The default and largest `max_bytes`, as the tool descriptions state it.
    const DEFAULT_BYTES: usize = 4096;
    const MAX_BYTES: usize = 16384;

    /// A bare port that answers whatever it is first sent with `reply`.
    fn port_answering(reply: Vec<u8>) -> String {
        use std::io::Read;
        use std::os::fd::FromRawFd;
        let (mut master, mut slave): (libc::c_int, libc::c_int) = (0, 0);
        let mut name = [0 as libc::c_char; 256];
        // SAFETY: valid out-pointers, and a name buffer longer than any path
        // under /dev/pts.
        let (mut master, path) = unsafe {
            let rc = libc::openpty(
                &mut master,
                &mut slave,
                name.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            assert_eq!(rc, 0, "openpty failed");
            let path = std::ffi::CStr::from_ptr(name.as_ptr());
            let path = path.to_str().unwrap().to_string();
            (std::fs::File::from_raw_fd(master), path)
        };
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            if master.read(&mut buf).is_ok() {
                let _ = master.write_all(&reply);
            }
            // Hold both ends: the port must not drop while the test reads.
            std::thread::sleep(Duration::from_secs(30));
            // SAFETY: the slave end opened above, closed once.
            unsafe { libc::close(slave) };
        });
        path
    }

    /// The exact bytes of a `serial_receive` answer.
    fn received(v: &Value) -> Vec<u8> {
        match v["data_hex"].as_str() {
            Some(hex) => hex_bytes(hex),
            None => v["buffer"].as_str().expect("buffer").as_bytes().to_vec(),
        }
    }

    fn sha256_of(dev: &FakeDevice) -> String {
        let events = dev.events_of("cmd");
        let hash = events.iter().rev().find_map(|e| e["sha256"].as_str());
        hash.expect("a hexdump event").to_string()
    }

    fn sha256(bytes: &[u8]) -> String {
        let mut child = Command::new("sha256sum")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("sha256sum");
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout)[..64].to_string()
    }

    /// `data_hex` used to be the hex of the lossily decoded text: every byte
    /// from 0x80 up came back as EF BF BD.
    #[test]
    fn all_256_byte_values_round_trip_through_serial_probe() {
        let all: Vec<u8> = (0..=255).collect();
        let port = port_answering(all.clone());
        let mut mcp = McpChild::start(None);
        let probe = mcp
            .call(
                "serial_probe",
                json!({"port": port, "send": "go", "read_ms": 500}),
            )
            .ok();
        assert_eq!(hex_bytes(probe["data_hex"].as_str().unwrap()), all);
        assert_eq!(probe["bytes_received"], json!(256), "{probe}");
        assert_eq!(probe["truncated"], json!(false), "{probe}");
    }

    /// A probe on an open session returns this call's data, not what the
    /// session had already received, and says which rate the port runs at.
    #[test]
    fn a_probe_on_an_open_session_returns_only_new_data_at_the_real_baud() {
        let dev = FakeDevice::spawn(&["--seed", "7", "--baud", "115200"]);
        let mut mcp = McpChild::start(None);
        let sid = direct_connect(&mut mcp, &dev);
        send(&mut mcp, &sid, "version\r\n");
        wait_for(&mut mcp, &sid, "Zephyr version");

        let probe = mcp
            .call(
                "serial_probe",
                json!({"port": dev.link, "send": "token\\r\\n", "wait_for": dev.prompt()}),
            )
            .ok();
        assert_eq!(probe["reused_existing_session"], json!(true), "{probe}");
        assert_eq!(probe["baud"], json!(115200), "{probe}");
        let data = probe["data"].as_str().unwrap();
        assert!(data.contains("token: "), "{probe}");
        assert!(!data.contains("Zephyr version"), "old data: {probe}");
        assert_eq!(
            hex_bytes(probe["data_hex"].as_str().unwrap()),
            data.as_bytes()
        );

        // Asking for another rate is refused before anything is sent.
        let err = mcp
            .call(
                "serial_probe",
                json!({"port": dev.link, "baud": 9600, "send": "version\\r\\n"}),
            )
            .err();
        assert!(
            err.contains("115200") && err.contains("9600"),
            "the error should name both rates: {err}"
        );
        assert_eq!(device_cmds(&dev), vec!["version", "token"]);

        let info = mcp.call("session_info", json!({"session_id": sid})).ok();
        assert_eq!(info["baud"], json!(115200), "{info}");
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }

    /// A reply larger than the cap arrives in pieces that join up exactly, and
    /// no piece is over the cap.
    #[test]
    fn a_large_reply_is_capped_and_read_on_to_the_end() {
        const N: usize = 20_000;
        let dev = FakeDevice::spawn(&["--seed", "7", "--no-echo"]);
        let mut mcp = McpChild::start(None);
        let probe = mcp
            .call(
                "serial_probe",
                json!({
                    "port": dev.link,
                    "send": format!("hexdump {N}\\r\\n"),
                    "wait_for": "END",
                    "timeout_sec": 10,
                    "keep_open": true,
                }),
            )
            .ok();
        assert_eq!(probe["matched"], json!(true), "{probe}");
        assert_eq!(probe["truncated"], json!(true), "{probe}");
        assert!(probe["bytes_received"].as_u64().unwrap() > N as u64);
        assert!(
            probe["note"].as_str().unwrap().contains("serial_receive"),
            "{probe}"
        );
        let mut got = hex_bytes(probe["data_hex"].as_str().unwrap());
        // A cut may stop up to three bytes early to keep a character whole.
        assert!((DEFAULT_BYTES - 3..=DEFAULT_BYTES).contains(&got.len()));

        // Continue without naming a cursor, then with an oversized request.
        let sid = probe["session_id"].as_str().unwrap().to_string();
        let mut args = json!({"session_id": sid});
        let mut cap = DEFAULT_BYTES;
        loop {
            let next = mcp.call("serial_receive", args.clone()).ok();
            let piece = received(&next);
            assert!(piece.len() <= cap, "{} bytes", piece.len());
            assert_eq!(next["cursor"].as_u64(), probe_end(&probe, got.len()));
            got.extend(piece);
            if next["truncated"] == json!(false) {
                break;
            }
            args = json!({
                "session_id": sid, "cursor": next["next_cursor"], "max_bytes": 1_000_000,
            });
            cap = MAX_BYTES;
        }
        let start = format!("BEGIN {N}\r\n").len();
        assert_eq!(sha256(&got[start..start + N]), sha256_of(&dev));

        // Nothing new since: an empty read, not the buffer again.
        let again = mcp.call("serial_receive", json!({"session_id": sid})).ok();
        assert_eq!(again["buffer"], json!(""), "{again}");
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }

    /// Where byte `n` of a probe's reply sits in the session.
    fn probe_end(probe: &Value, n: usize) -> Option<u64> {
        Some(probe["cursor"].as_u64()? + n as u64)
    }

    /// `hex_dump` returned every row the session had, about 100 characters
    /// each, on every call.
    #[test]
    fn hex_dump_is_capped_and_continues_where_it_stopped() {
        const N: usize = 5_000;
        let dev = FakeDevice::spawn(&["--seed", "3", "--no-echo"]);
        let mut mcp = McpChild::start(None);
        let sid = direct_connect(&mut mcp, &dev);
        send(&mut mcp, &sid, &format!("hexdump {N}\r\n"));
        wait_for(&mut mcp, &sid, "END");

        let mut rx = Vec::new();
        let mut calls = 0;
        loop {
            let reply = mcp.call("hex_dump", json!({"session_id": sid}));
            let dump = reply.ok();
            calls += 1;
            let mut bytes = 0;
            for e in dump["entries"].as_array().unwrap() {
                let row = hex_bytes(e["hex"].as_str().unwrap());
                bytes += row.len();
                if e["direction"] == "RX" {
                    assert_eq!(e["offset"].as_u64(), Some(rx.len() as u64));
                    rx.extend(row);
                }
            }
            assert!(bytes <= 2048, "{bytes} bytes in one dump");
            assert!(reply.text().len() < 24_000, "{} chars", reply.text().len());
            if dump["truncated"] == json!(false) {
                break;
            }
        }
        assert!(calls > 1, "a {N}-byte dump should not fit one call");
        let start = format!("BEGIN {N}\r\n").len();
        assert_eq!(sha256(&rx[start..start + N]), sha256_of(&dev));
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }

    /// A client starts a new MCP process per session, and the headless session
    /// lives on. Its stderr pipe went with the old process, and the first line
    /// it printed there, at the next port drop, used to kill it.
    #[test]
    fn a_headless_session_survives_a_port_drop_after_an_mcp_restart() {
        let dev = FakeDevice::spawn(&["--seed", "4", "--no-echo"]);
        let mut mcp = McpChild::start(None);
        let opened = mcp
            .call(
                "direct_connect",
                json!({"port": dev.link, "reconnect": true}),
            )
            .ok();
        let sid = opened["session_id"].as_str().unwrap().to_string();
        let pid = opened["pid"].as_u64().unwrap() as u32;
        send(&mut mcp, &sid, "version\r\n");
        wait_for(&mut mcp, &sid, "Zephyr version");

        mcp.restart();
        for cmd in ["unplug", "replug"] {
            assert_eq!(dev.control(cmd)["ok"], json!(true));
            std::thread::sleep(Duration::from_millis(500));
        }
        let reconnected = eventually(Duration::from_secs(8), || {
            let info = mcp.call("session_info", json!({"session_id": sid})).json();
            info["connected"] == json!(true)
        });
        assert!(pid_alive(pid), "the session died with the port");
        assert!(reconnected, "the session never came back");

        send(&mut mcp, &sid, "token\r\n");
        wait_for(&mut mcp, &sid, "token: ");
        // What was captured before the drop is still there.
        let all = mcp
            .call("serial_receive", json!({"session_id": sid, "cursor": 0}))
            .ok();
        assert!(all["buffer"].as_str().unwrap().contains("Zephyr version"));
        mcp.call("direct_disconnect", json!({"session_id": sid}))
            .ok();
    }
}
