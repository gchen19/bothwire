# Binate MCP Server

The `binate-mcp` binary is a [Model Context Protocol](https://modelcontextprotocol.io) server that exposes Binate's serial-control capabilities as tool calls. AI agents (Claude Code, Claude Desktop, Cursor, etc.) can connect to it over stdio and drive live serial sessions — list ports, open connections, send/receive data, inspect hex buffers, toggle protocol decoders.

The MCP server is a thin translation layer over the existing Unix-domain socket protocol at `/tmp/binate-app.sock` (app-level) and `/tmp/binate-{session-id}.sock` (per-session). **The Binate app — or a `binate direct` headless session — must be running** for tools to work.

## Build & install

```bash
cd binate-ui/src-tauri
cargo build --release --bin binate-mcp
# Binary lands at target/release/binate-mcp
```

Install somewhere on your PATH, e.g.:

```bash
cp target/release/binate-mcp /usr/local/bin/
```

## Claude Code integration

Add an `mcpServers` entry to your Claude Code config (`~/.claude.json` or project-scoped `.mcp.json`):

```json
{
  "mcpServers": {
    "binate": {
      "command": "/usr/local/bin/binate-mcp",
      "args": []
    }
  }
}
```

Then restart Claude Code — it discovers and exposes the 18 tools automatically.

## Claude Desktop integration

Edit `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS (or the equivalent on Windows/Linux):

```json
{
  "mcpServers": {
    "binate": {
      "command": "/usr/local/bin/binate-mcp"
    }
  }
}
```

Restart Claude Desktop.

## Tools reference (20 tools)

Every tool returns a JSON string. On success: the underlying socket response (shape documented in `app_control_server.rs` / `script_server.rs`). On failure: `{"ok": false, "error": "..."}`.

### Core serial (6)

| Tool | Description |
|---|---|
| `ports_list` | List available serial ports on the host. |
| `serial_connect` | Open a new serial session. Args: `port`, optional `baud` (default 115200). Returns `session_id`. |
| `serial_send` | Send text (or hex bytes when `hex: true`) to a session. Args: `data`, optional `hex`, optional `session_id`. |
| `serial_receive` | Return buffered RX data, or wait for a literal pattern if `wait_for` is provided. Args: optional `wait_for`, `timeout_sec` (default 5), `session_id`. |
| `session_info` | Return session metadata (port, baud, byte counters, connection state). Args: optional `session_id`. |
| `session_disconnect` | Close a session. Args: `session_id` (required). |

### Session management (5)

| Tool | Description |
|---|---|
| `sessions_list` | List every open session. |
| `session_select` | Make a session the active one (focused in the GUI). Args: `session_id`. |
| `modem_status` | Read DTR/RTS/CTS/DSR/DCD/RI. Args: optional `session_id`. |
| `modem_set` | Assert or clear DTR/RTS. Args: `signal` (`"dtr"` or `"rts"`), `enabled`, optional `session_id`. |
| `send_break` | Send a break signal. Args: optional `session_id`. |

### Hex / decoder (6)

| Tool | Description |
|---|---|
| `hex_dump` | Dump the session's current hex buffer. Args: optional `session_id`. |
| `hex_clear` | Clear the hex buffer. |
| `decoder_list` | List all registered decoders with enabled status. |
| `decoder_enable` | Enable a decoder. Args: `decoder_id`, optional `session_id`. |
| `decoder_disable` | Disable a decoder. |
| `decoder_messages` | Return the session's most recent decoded messages. |

### Headless sessions (2)

These do **not** require the Binate GUI — they shell out to the `binate direct`
CLI and manage the child process inside the MCP server.

| Tool | Description |
|---|---|
| `direct_connect` | Start a standalone headless serial session via `binate direct --background`. Args: `port`, optional `baud` (default 115200), optional `reconnect` (bool). Returns `{ok, session_id, pid, socket, port, baud}`. The reported `session_id` works with every other per-session tool. |
| `direct_disconnect` | Kill a session started by `direct_connect`. Args: `session_id`. Returns `{ok, session_id, pid, stopped}`. Errors if the id isn't tracked by this server. |

`direct_connect` locates the `binate` binary via `BINATE_BIN` (env override) →
sibling of the `binate-mcp` executable (both land in the same `target/` dir) →
bare `binate` on `PATH`. Children are tracked in an in-process registry keyed by
session id, so `direct_disconnect` can find and reap them. Sessions are also torn
down when the MCP server process exits.

### App-level (1)

| Tool | Description |
|---|---|
| `app_status` | Whether Binate is running, version, session/profile counts. |

## Implemented in v2

- **`direct_connect` / `direct_disconnect`** — done (see *Headless sessions*
  above). The MCP server can now bring up a serial session with no GUI running.

## Still deferred

The following roadmap items remain unimplemented — they need more design work
and/or protocol changes:

| Item | Why deferred | Concrete plan |
|---|---|---|
| **Streaming tools** (`follow_hex`/`follow_decoder`/`follow_traffic`) | Need a persistent subscribe-socket reader per tool call; MCP push semantics decision. | See *Design notes — streaming tools* below. |
| **Router tools** (`router_start`/`_stop`/`_pause`/`_resume`/`_status`/`_traffic`/`_clear`) | No router command set on the app control socket yet. | See *Design notes — router tools* below. |

### Design notes — streaming tools (`follow_hex` / `follow_decoder` / `follow_traffic`)

The wire protocol already exists: the per-session socket accepts a `subscribe`
command and then pushes newline-delimited JSON *events* (`{"event": ...}`)
interleaved with normal `{"ok": ...}` responses, until `unsubscribe`/disconnect.
This is exactly what the Swift/Rust CLI's `StreamingSocketClient` consumes for
`binate follow`.

The open question is **how to expose a continuous stream over MCP**, since a tool
call is request/response. Two options, in order of preference:

1. **Bounded "collect window" tool (recommended first cut).** Each `follow_*`
   tool takes `duration_sec` (and/or `max_events`) and a `session_id`. It opens
   a second connection to the session socket, sends `subscribe` with the right
   channel (`hex` / `decoder` / `traffic`), reads events with a line-buffered
   loop (mirror `read_session_id`'s thread+`mpsc::recv_timeout` pattern, but loop
   until the deadline or cap), sends `unsubscribe`, and returns the collected
   events as a JSON array. Fully synchronous-friendly, no new MCP surface, and
   composes with the agent loop (call again to keep tailing).
   - Touch-points: new `follow_*` tools + a `collect_events(socket, channel,
     deadline, cap)` helper in `binate_mcp.rs`; reuse `session_socket()` /
     `resolve_session()`. Confirm the exact `subscribe` channel argument names in
     `script_server.rs` / `app_control_server.rs` (`hex`, `decoder`, `traffic`).
2. **True MCP streaming notifications.** rmcp can emit progress/notification
   messages mid-call. A `follow_*` tool would spawn a tokio task holding the
   subscribe socket and forward each event as an MCP notification keyed by a
   `subscription_id`, with a separate `follow_stop` tool. Heavier: needs a
   subscription registry (parallel to `DirectRegistry`), lifecycle/cancellation,
   and care around rmcp's notification API stability. Defer until option 1 is in
   and the rmcp streaming API is pinned.

### Design notes — router tools

Router/sniffer today is a Tauri-command + GUI feature (`src-tauri/src/router.rs`,
`RouterEngine`); there is **no app-control-socket command set** for it, so the
MCP server has nothing to call. Prerequisite work, in order:

1. **Extend `app_control_server.rs`** with a router command family that wraps the
   existing `RouterEngine`: `router_start` (args: `port_a`, `port_b`, serial
   configs, `auto_start`), `router_stop`, `router_pause`, `router_resume`,
   `router_status` (state + byte counters + config-mismatch alerts),
   `router_traffic` (recent `RouterTrafficStore` entries, hex+ASCII+direction),
   and `router_clear`. These mirror the methods already on `RouterEngine` /
   `RouterTrafficStore`, so the handler is mostly marshalling.
2. **Add matching MCP tools** in `binate_mcp.rs` that forward to those app-socket
   commands via `send_app_cmd` (router is app-level, not per-session) — a thin
   layer like the existing session-management tools.
3. **Stream router traffic** through the streaming mechanism above
   (`follow_traffic` already targets the router's `traffic` channel).

Touch-points: `src-tauri/src/app_control_server.rs` (new command arm + router
handle access), `src-tauri/src/router.rs` (expose start/stop/status if not
already reachable from the control server), `src-tauri/src/bin/binate_mcp.rs`
(new tools), and the `binate` CLI for parity (`bin/binate.rs`).

## Test plan

This test plan assumes:
- Binate app (Tauri build) or `binate direct /dev/pts/XX` is running.
- `binate-mcp` is installed and configured for Claude Code / Claude Desktop as above.
- For loopback: a `socat -d -d pty,raw,echo=0 pty,raw,echo=0` pair, or a USB-serial adapter with TX-RX jumpered.

Work through each row with the agent. **Expected output is the shape of the JSON payload, not exact bytes.** The agent should be able to drive each call unassisted once prompted ("list serial ports", "connect to /dev/pts/4 at 9600 baud", etc.).

### Section 1 — Discovery + lifecycle

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Is Binate running?" | `app_status` | `ok: true`, `running: true`, version string returned. |
| 2 | "List the serial ports on this host." | `ports_list` | Array of port objects; at least the expected `socat` or USB-serial device visible. |
| 3 | "Show me every open session." | `sessions_list` | Array (possibly empty). |
| 4 | "Open a serial connection to `/dev/pts/4` at 9600 baud." | `serial_connect` | Returns `{"ok": true, "session_id": "..."}`. |
| 5 | "List sessions again." | `sessions_list` | New session visible with matching port + baud. |
| 6 | "Make that session the active one." | `session_select` | `ok: true`. UI sidebar highlight moves (verify by eye). |
| 7 | "Close the session." | `session_disconnect` | `ok: true`. Session disappears from `sessions_list`. |

### Section 2 — Data I/O

Pre-req: a loopback pair. Open sessions on both ends (the MCP agent on one, `screen` or raw `cat` on the other — or open two MCP sessions at once).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Send 'hello\n' to the active session." | `serial_send` (text) | `ok: true`. Receiving end sees `hello\n`. |
| 2 | "Send the bytes DE AD BE EF." | `serial_send` with `hex: true` | Receiving end sees 4 bytes `0xDE 0xAD 0xBE 0xEF`. |
| 3 | From the receiving side, send `PING\n`. On the MCP side: "Wait for 'PING' with a 3-second timeout." | `serial_receive` with `wait_for: "PING"` | `ok: true`, buffer contains the matched data. |
| 4 | "Wait for 'NEVER' with a 2-second timeout" (with no input). | `serial_receive` | `ok: false, timeout: true` (or similar structure — confirm from response). |
| 5 | "Show me the current receive buffer." | `serial_receive` (no `wait_for`) | Returns accumulated RX bytes. |
| 6 | "Show me session info." | `session_info` | Reports `bytes_received > 0` and `bytes_sent > 0`. |

### Section 3 — Modem signals

Needs a USB-serial adapter or a socat-pty pair (the latter won't report most modem lines, so adapt expectations).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "What's the modem signal state?" | `modem_status` | Object with DTR/RTS/CTS/DSR/DCD/RI booleans. |
| 2 | "Assert DTR." | `modem_set` (`signal: "dtr"`, `enabled: true`) | `ok: true`. Subsequent `modem_status` shows `dtr: true`. |
| 3 | "Clear RTS." | `modem_set` | `ok: true`. Next `modem_status` shows `rts: false`. |
| 4 | "Send a break." | `send_break` | `ok: true`. Receiving end sees a framing break. |

### Section 4 — Hex view

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Send 'AB' and show me the hex view." | `serial_send`, `hex_dump` | `hex_dump` lists recent bytes with tx/rx direction tags. |
| 2 | "Clear the hex view." | `hex_clear` | `ok: true`. Next `hex_dump` is empty or shows only new bytes. |

### Section 5 — Protocol decoders

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "List all loaded decoders for this session." | `decoder_list` | Array of `{id, name, enabled}`. |
| 2 | "Enable the AT command decoder." | `decoder_enable` | `ok: true`. `decoder_list` shows it enabled. |
| 3 | "Send `AT\r\n`, then show decoded messages." | `serial_send`, `decoder_messages` | Decoded message carries AT command fields. |
| 4 | "Disable the AT decoder." | `decoder_disable` | `ok: true`. New messages no longer decoded. |

### Section 6 — Error paths

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | Stop Binate. "Is it running?" | `app_status` | `{"ok": false, "error": "Socket not found at /tmp/binate-app.sock. Is Binate running?"}`. |
| 2 | Restart Binate (no active session). "Send 'hi'." | `serial_send` | `{"ok": false, "error": "No active session; pass session_id"}`. |
| 3 | "Call modem_set with signal='dcd'." | `modem_set` | `{"ok": false, "error": "Unknown signal 'dcd' (expected 'dtr' or 'rts')"}`. |
| 4 | "Close session 'does-not-exist'." | `session_disconnect` | `{"ok": false, "error": ...}` from `close_session` handler. |

### Section 7 — Workflow composability

These verify the agent can chain tool calls to accomplish a task.

| # | Agent prompt | Expected tool chain |
|---|---|---|
| 1 | "Connect to the first available USB serial port at 115200 baud and send `AT\r\n`, then tell me what came back in the next 2 seconds." | `ports_list` → `serial_connect` → `serial_send` → `serial_receive` (wait_for or raw buffer) |
| 2 | "Enable every decoder this session supports, send `AT+CSQ\r\n`, then show me any decoded responses." | `decoder_list` → `decoder_enable` (per id) → `serial_send` → `decoder_messages` |
| 3 | "Write a summary of what's on port X: list open sessions, pick the one connected to X, and report its byte counters and modem state." | `sessions_list` → `session_info` → `modem_status` |

### Section 8 — Headless sessions (no GUI)

These work with **no Binate app running** — `direct_connect` shells out to the
`binate` CLI. Needs a loopback or USB-serial port (or a `socat` pty pair).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Open a headless serial session on `/dev/pts/4` at 9600 baud." | `direct_connect` | `{"ok": true, "session_id": "...", "pid": N, "socket": "..."}`. A `binate` process is now running. |
| 2 | "Send `AT\r\n` to that session and show me what comes back." | `serial_send` → `serial_receive` (with the returned `session_id`) | Per-session tools work against the headless session id. |
| 3 | "Open a headless session on a port that doesn't exist." | `direct_connect` | `{"ok": false, "error": "binate direct exited before reporting a session id: Error: ..."}` (child reaped, nothing tracked). |
| 4 | "Stop the headless session." | `direct_disconnect` | `{"ok": true, "stopped": true}`. The `binate` child process is gone. |
| 5 | "Stop session 'bogus'." | `direct_disconnect` | `{"ok": false, "error": "No headless session 'bogus' is tracked by this MCP server"}`. |

### Known limitations / expected failures

- **Router tools** (not implemented in v1): the agent should fall back to saying "not available" rather than silently hanging.
- **Streaming** (not implemented in v1): `serial_receive` with `wait_for` is polling-based. There is no push-stream of RX bytes yet.
- **Timeout on `serial_receive`**: the socket read has a 10-second hard ceiling. `wait_for` with `timeout_sec > 10` will return at the 10-second mark regardless.

## Implementation notes

- Binary: `binate-ui/src-tauri/src/bin/binate_mcp.rs` (single file, including tests).
- Uses `rmcp 1.5` with `#[tool_router]` + `#[tool]` macros, `stdio` transport, tokio multi-thread runtime.
- Socket helper (`send_socket_command`) lives inline — intentionally duplicated from `bin/binate.rs` to keep the MCP binary independent of the main CLI. If the two drift, fix both.
- Unit tests (`src/bin/binate_mcp.rs::tests`) use a fake Unix socket listener that captures the request and replies with a canned response. These don't need the Binate app. The headless-session tests use a tiny throwaway shell script as a stand-in for the `binate` binary (`BINATE_BIN` override), so they exercise the spawn/parse/kill path without serial hardware.
- `direct_connect`/`direct_disconnect` track child processes in `DirectRegistry` (an `Arc<Mutex<HashMap<session_id, Child>>>` shared across handler clones). Startup is detected by reading the child's stdout `Session:` line on a worker thread with an `mpsc::recv_timeout` ceiling (`DIRECT_STARTUP_TIMEOUT`, 10s); on failure the child is killed and its stderr surfaced.
- Otherwise does **not** modify the app or existing CLI — purely additive.
