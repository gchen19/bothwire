# MacTerm MCP Server

The `macterm-mcp` binary is a [Model Context Protocol](https://modelcontextprotocol.io) server that exposes MacTerm's serial-control capabilities as tool calls. AI agents (Claude Code, Claude Desktop, Cursor, etc.) can connect to it over stdio and drive live serial sessions — list ports, open connections, send/receive data, inspect hex buffers, toggle protocol decoders.

The MCP server is a thin translation layer over the existing Unix-domain socket protocol at `/tmp/macterm-app.sock` (app-level) and `/tmp/macterm-{session-id}.sock` (per-session). **The MacTerm app — or a `macterm direct` headless session — must be running** for tools to work.

## Build & install

```bash
cd macterm-ui/src-tauri
cargo build --release --bin macterm-mcp
# Binary lands at target/release/macterm-mcp
```

Install somewhere on your PATH, e.g.:

```bash
cp target/release/macterm-mcp /usr/local/bin/
```

## Claude Code integration

Add an `mcpServers` entry to your Claude Code config (`~/.claude.json` or project-scoped `.mcp.json`):

```json
{
  "mcpServers": {
    "macterm": {
      "command": "/usr/local/bin/macterm-mcp",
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
    "macterm": {
      "command": "/usr/local/bin/macterm-mcp"
    }
  }
}
```

Restart Claude Desktop.

## Tools reference (v1 — 18 tools)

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

### App-level (1)

| Tool | Description |
|---|---|
| `app_status` | Whether MacTerm is running, version, session/profile counts. |

## Deferred to v2

The following roadmap items are **not** included in this first cut — they need more design work and/or test rigs:

| Item | Why deferred |
|---|---|
| **Router tools** (`router_start`/`_stop`/`_pause`/`_resume`/`_status`/`_traffic`/`_clear`) | Router is a GUI-only feature at present; there's no Unix-socket protocol for it yet. Adding those commands means extending `app_control_server.rs` first. |
| **Streaming tools** (`follow_hex`/`follow_decoder`/`follow_traffic`) | MCP notifications/streaming is still stabilizing and would require a persistent socket-reader loop per tool call. Defer until the v2 design is clearer. |
| **`direct_connect`** (headless serial from MCP) | Shell-out pattern is easy but needs PID tracking + clean shutdown. Low priority since the user can start a headless session externally and use the other tools against it. |

## Test plan

This test plan assumes:
- MacTerm app (Tauri build) or `macterm direct /dev/pts/XX` is running.
- `macterm-mcp` is installed and configured for Claude Code / Claude Desktop as above.
- For loopback: a `socat -d -d pty,raw,echo=0 pty,raw,echo=0` pair, or a USB-serial adapter with TX-RX jumpered.

Work through each row with the agent. **Expected output is the shape of the JSON payload, not exact bytes.** The agent should be able to drive each call unassisted once prompted ("list serial ports", "connect to /dev/pts/4 at 9600 baud", etc.).

### Section 1 — Discovery + lifecycle

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Is MacTerm running?" | `app_status` | `ok: true`, `running: true`, version string returned. |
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
| 1 | Stop MacTerm. "Is it running?" | `app_status` | `{"ok": false, "error": "Socket not found at /tmp/macterm-app.sock. Is MacTerm running?"}`. |
| 2 | Restart MacTerm (no active session). "Send 'hi'." | `serial_send` | `{"ok": false, "error": "No active session; pass session_id"}`. |
| 3 | "Call modem_set with signal='dcd'." | `modem_set` | `{"ok": false, "error": "Unknown signal 'dcd' (expected 'dtr' or 'rts')"}`. |
| 4 | "Close session 'does-not-exist'." | `session_disconnect` | `{"ok": false, "error": ...}` from `close_session` handler. |

### Section 7 — Workflow composability

These verify the agent can chain tool calls to accomplish a task.

| # | Agent prompt | Expected tool chain |
|---|---|---|
| 1 | "Connect to the first available USB serial port at 115200 baud and send `AT\r\n`, then tell me what came back in the next 2 seconds." | `ports_list` → `serial_connect` → `serial_send` → `serial_receive` (wait_for or raw buffer) |
| 2 | "Enable every decoder this session supports, send `AT+CSQ\r\n`, then show me any decoded responses." | `decoder_list` → `decoder_enable` (per id) → `serial_send` → `decoder_messages` |
| 3 | "Write a summary of what's on port X: list open sessions, pick the one connected to X, and report its byte counters and modem state." | `sessions_list` → `session_info` → `modem_status` |

### Known limitations / expected failures

- **Router tools** (not implemented in v1): the agent should fall back to saying "not available" rather than silently hanging.
- **Streaming** (not implemented in v1): `serial_receive` with `wait_for` is polling-based. There is no push-stream of RX bytes yet.
- **Timeout on `serial_receive`**: the socket read has a 10-second hard ceiling. `wait_for` with `timeout_sec > 10` will return at the 10-second mark regardless.

## Implementation notes

- Binary: `macterm-ui/src-tauri/src/bin/macterm_mcp.rs` (single file, ~450 lines including tests).
- Uses `rmcp 1.5` with `#[tool_router]` + `#[tool]` macros, `stdio` transport, tokio multi-thread runtime.
- Socket helper (`send_socket_command`) lives inline — intentionally duplicated from `bin/macterm.rs` to keep the MCP binary independent of the main CLI. If the two drift, fix both.
- Unit tests (`src/bin/macterm_mcp.rs::tests`) use a fake Unix socket listener that captures the request and replies with a canned response. These don't need the MacTerm app.
- Does **not** modify the app or existing CLI — purely additive.
