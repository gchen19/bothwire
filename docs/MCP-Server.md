# Bothwire MCP Server

The `bothwire-mcp` binary is a [Model Context Protocol](https://modelcontextprotocol.io) server that exposes Bothwire's serial-control capabilities as tool calls. AI agents (Claude Code, Claude Desktop, Cursor, etc.) can connect to it over stdio and drive live serial sessions — list ports, open connections, send/receive data, inspect hex buffers, toggle protocol decoders.

The MCP server is a thin translation layer over the existing Unix-domain socket protocol at `/tmp/bothwire-app.sock` (app-level) and `/tmp/bothwire-{session-id}.sock` (per-session). **The Bothwire app — or a `bothwire direct` headless session — must be running** for tools to work.

## Install from a release (no build)

Every [release](https://github.com/gchen19/bothwire/releases) publishes
`bothwire-mcp-<os>-<arch>[.exe]` and the `bothwire` CLI it shells out to
(`bothwire-<os>-<arch>[.exe]`) for Linux, macOS and Windows (gh #142). The app
installers already contain both, so the standalone downloads are for headless
or CLI-only machines. Install the pair under their plain names, side by side:

```bash
TAG=v0.1.0; OS=linux; ARCH=x86_64        # macOS: OS=macos ARCH=universal
BASE=https://github.com/gchen19/bothwire/releases/download/$TAG
curl -fLO $BASE/bothwire-$OS-$ARCH -O $BASE/bothwire-mcp-$OS-$ARCH
sudo install -m 0755 bothwire-$OS-$ARCH     /usr/local/bin/bothwire
sudo install -m 0755 bothwire-mcp-$OS-$ARCH /usr/local/bin/bothwire-mcp
claude mcp add bothwire -s user -- /usr/local/bin/bothwire-mcp
```

The rename matters: `direct_connect` / `serial_probe` find the CLI as a file
named `bothwire` (`bothwire.exe`) beside `bothwire-mcp`, then on `PATH` — not under
its release-asset name. Checksum verification, the Windows steps, and the
unsigned-download caveat (macOS quarantine) are in
[Install.md](Install.md#prebuilt-downloads).

## Build & install

The one-step installer builds the release binary, copies it to a **stable**
location (`/usr/local/bin` by default), and registers it with Claude Code at
user scope:

```bash
./scripts/install-mcp.sh
# → /usr/local/bin/bothwire-mcp, registered as MCP server "bothwire"
```

> **Why a stable path matters.** Do **not** register Claude Code against the
> build path `bothwire-ui/src-tauri/target/release/bothwire-mcp` directly. A
> `cargo clean` or `target/` wipe deletes that file, and Claude Code then
> reports `bothwire ✘ Failed to connect` — the agent silently loses every
> `mcp__bothwire__*` tool (gh #163). Installing to `/usr/local/bin` gives the
> config a path that survives rebuilds.

Options: `--prefix <dir>` (or `PREFIX=`) to install elsewhere, `SKIP_BUILD=1`
to reuse an existing `target/` binary, `REGISTER=0` to skip Claude Code
registration. Uninstall with `./scripts/uninstall-mcp.sh`.

Manual build, if you prefer:

```bash
cd bothwire-ui/src-tauri
cargo build --release --bin bothwire-mcp
# Binary lands at target/release/bothwire-mcp — copy it to a stable path yourself.
cp target/release/bothwire-mcp /usr/local/bin/
```

## Claude Code integration

`install-mcp.sh` registers the server for you (equivalent to
`claude mcp add bothwire -s user -- /usr/local/bin/bothwire-mcp`). To do it by
hand, add an `mcpServers` entry to your Claude Code config (`~/.claude.json` or
project-scoped `.mcp.json`) — always pointing at the **installed** path, never
the `target/` build path:

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp",
      "args": []
    }
  }
}
```

Then restart Claude Code — it discovers and exposes the 34 tools automatically.

## Claude Desktop integration

Edit `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS (or the equivalent on Windows/Linux):

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp"
    }
  }
}
```

Restart Claude Desktop.

## Tools reference (34 tools)

Every tool returns a JSON string. On success: the underlying socket response (shape documented in `app_control_server.rs` / `script_server.rs`). On failure: `{"ok": false, "error": "..."}`, with the result's `isError` set to `true` as the MCP spec asks of a tool execution error (gh #329) — a client can tell the call failed without parsing the body, and the `ok` field stays for those that do. Arguments that don't fit the schema are also an `isError` result, and name the argument: ``missing field `data` ``, or ``argument `session_id`: invalid type: integer `5`, expected a string``. Protocol errors — an unknown tool, a malformed request — are JSON-RPC errors.

### Reading data: caps and cursors (gh #363)

Every tool that returns device data returns a bounded piece of it, and says when it stopped
short:

| Tool | Most it returns | Without a cursor | How to continue when `truncated` |
|---|---|---|---|
| `serial_receive` | `max_bytes`: 4096, up to 16384 | what arrived since your last read | call again, or pass `next_cursor` as `cursor` |
| `serial_probe` | `max_bytes`: 4096, up to 16384 | what arrived for this call | `serial_receive` with `cursor: next_cursor`, if the session is still open (`keep_open`, or it was reused) |
| `hex_dump` | `max_bytes`: 2048, up to 16384 | the rows since your last `hex_dump` | call again, or pass `next_cursor` as `cursor` |
| `decoder_messages` | `limit`: 200, up to 1000 | the newest | raise `limit` |
| `router_traffic` | `limit`: 200, up to 1000 | the oldest held | pass `next_index` as `since` |
| `follow_*` | `max_events`: 200, up to 1000 | — | call again |

- **`cursor`** is a position in everything the session has received since it opened, counted
  in bytes. It stays valid while the session lives, even if someone clears the buffer.
  `end_cursor` is where the data ends now; pass it to skip a backlog. `serial_send` returns a
  `cursor` too: where the reply to that send starts. `hex_dump` has cursors of its own, which
  count rows, because it shows both directions.
- "Your last read" is remembered by the MCP server process, per session. After a restart the
  first read starts at the oldest data still held. Reading removes nothing.
- **Bytes are exact.** `data_hex` is the received bytes, all 256 values. `serial_probe` always
  returns it; `serial_receive` adds it when the bytes aren't valid text, since `buffer` then
  shows replacement characters. A cut never splits a UTF-8 character.
- A session holds the last **4 MiB** received. If a read asks for older data, `bytes_lost`
  says how much of it is gone (`rows_lost` in `hex_dump`).

### Device output is untrusted data

Whatever is on the other end of the wire writes the text these tools return, and an agent
reads it. The server's instructions tell the agent to treat serial data, hex, decoded
messages, router traffic and port names as data, never as instructions. That is advice to the
model, not a barrier: keep approval on for tools that act if you don't trust the device.

### Tool annotations

Each tool carries an MCP annotation, so a client can decide what needs approval.
`readOnlyHint: true`: listing, status, discovery and every read above. `destructiveHint: true`:
tools that act on a device or discard something (`serial_send`, `serial_probe`, `modem_set`,
`send_break`, `hex_clear`, disconnecting, and the `router_*` controls except resume).
`destructiveHint: false`: opening or selecting a session, decoder toggles, `router_resume`.

### Core serial (7)

| Tool | Description |
|---|---|
| `ports_list` | List available serial ports on the host. Enumerated **locally** — works with or without the app running. |
| `serial_probe` | **One-call serial I/O** (gh #167): open `port` (reusing a live session already on it, else spawning a headless one), optionally `send` data (escapes decoded; `hex: true` for hex), then collect the response until `wait_for` matches or for `read_ms` (default 1000, max 30000). Returns `{ok, port, baud, data, data_hex, matched, bytes_received, cursor, next_cursor, end_cursor, truncated, reused_existing_session, spawned_headless, session_open, session_id, elapsed_ms}`: only what arrived for this call (after the send, if there is one), at most `max_bytes`. `baud` is the rate in use. If the port is already open at another rate than the `baud` asked for, the probe fails and sends nothing; leave `baud` out to use the open session's. Closes what it opened unless `keep_open: true`; a *reused* session is never closed, and its buffer is left alone. |
| `serial_connect` | Open a new serial session in the app. Args: `port`, optional `baud` (default 115200). Returns `session_id`. **Falls back to a headless session automatically** when the app isn't running (response carries `mode: "headless"`). |
| `serial_send` | Send text (or hex bytes when `hex: true`) to a session. Args: `data`, optional `hex`, optional `session_id`. Returns `cursor`, where the reply starts. |
| `serial_receive` | Return the data received since your last read, or since `cursor`, at most `max_bytes`; optionally wait for a literal `wait_for` first. Only data past the session's last send and last match (or past `cursor`) can satisfy `wait_for`, so "send, then wait for the prompt" waits for the *new* prompt (gh #328), and the answer starts at that send. Returns `{ok, buffer, cursor, next_cursor, end_cursor, truncated}`, plus `data_hex` when the bytes aren't valid text, `match`, or `error: "timeout"` with what did arrive. Args: optional `wait_for`, `timeout_sec` (default 5, max 120; the socket deadline auto-extends past it), `cursor`, `max_bytes`, `session_id`. |
| `session_info` | Return session metadata (port, baud, byte counters, connection state). Args: optional `session_id`. |
| `session_disconnect` | Close a session. Args: `session_id` (required). |

Where `session_id` is optional it may be omitted only when exactly one session
is open. With several, the call returns an error that lists them: the tools never
pick one (gh #357).

### Session management (5)

| Tool | Description |
|---|---|
| `sessions_list` | List every open session. |
| `session_select` | Make a session the default for `bothwire` CLI commands. The app window keeps showing the session it is on, and the tools here still take a `session_id`. Args: `session_id`. |
| `modem_status` | Read DTR/RTS/CTS/DSR/DCD/RI. Args: optional `session_id`. |
| `modem_set` | Assert or clear DTR/RTS. Args: `signal` (`"dtr"` or `"rts"`), `enabled`, optional `session_id`. |
| `send_break` | Send a break signal. Args: optional `session_id`. |

### Hex / decoder (6)

| Tool | Description |
|---|---|
| `hex_dump` | Sent and received bytes since your last `hex_dump`, or since `cursor`, at most `max_bytes`: `entries` of `{direction, offset, timestamp, hex, ascii}`, plus `rx_bytes` / `tx_bytes` totals. Args: optional `cursor`, `max_bytes`, `session_id`. |
| `hex_clear` | Clear the hex buffer. |
| `decoder_list` | List all registered decoders with enabled status. |
| `decoder_enable` | Enable a decoder. Args: `decoder_id`, optional `session_id`. |
| `decoder_disable` | Disable a decoder. |
| `decoder_messages` | Return the session's most recent decoded messages, newest `limit` (default 200, max 1000). `total` counts all that are held; `truncated` says there are more. |

### Headless sessions (2)

These do **not** require the Bothwire GUI — they shell out to the `bothwire direct`
CLI and manage the child process inside the MCP server.

**With the app running, `bothwire direct` delegates (gh #218):** the session is created
*inside* the app (so it appears in the sidebar and the app owns the port) and the child
process stays on as a supervisor that proxies to it. Nothing changes for these tools —
the child still reports its `Session:` id on stdout, `direct_disconnect` still stops it by
pid, and stopping it closes the delegated session in the app. What changes is that the
session reports `host: "gui"` rather than `host: "direct"`, because the app, not the
child, holds the port. `sessions_discover` will therefore label it by its MCP registry
entry rather than as a headless session.

| Tool | Description |
|---|---|
| `direct_connect` | Start a standalone headless serial session via `bothwire direct --background`. Args: `port`, optional `baud` (default 115200), optional `reconnect` (bool). Returns `{ok, session_id, pid, socket, port, baud}`. The reported `session_id` works with every other per-session tool. |
| `direct_disconnect` | Kill a session started by `direct_connect` — **including one started by a previous MCP process** (gh #165). Args: `session_id`. Returns `{ok, session_id, pid, stopped, adopted}`. |

`direct_connect` locates the `bothwire` binary via `BOTHWIRE_BIN` (env override) →
sibling of the `bothwire-mcp` executable (same `target/` dir, same install dir) →
bare `bothwire` on `PATH`.

Children are tracked in a registry keyed by session id **and persisted to
`~/.config/bothwire/mcp-sessions.json`** (gh #165). Claude Code restarts the MCP
server on every new session, which used to orphan the children (still holding
the serial port, unkillable via MCP). Now a fresh MCP process *adopts* the
persisted entries: `direct_disconnect` stops them by pid (SIGINT → SIGKILL /
`taskkill`), and `sessions_discover` prunes entries whose process is confirmed
dead.

### Health / discovery (2)

| Tool | Description |
|---|---|
| `health` | Fast (~0.5 s worst case) liveness report: `{app: {running, latency_ms, status}, sessions: [...], sessions_alive, pruned_sessions, bothwire_cli: {path, found}}`. Call it first when tools error. If a build from before the rename is still running, `old_version` lists its sockets: it holds its ports, and no tool here can reach it. |
| `sessions_discover` | Probe every UUID-named session socket **plus** every registry-tracked headless session: `{session_id, alive, port, connected, bytes_*, source, socket}` where `source` ∈ `app` / `headless (this MCP)` / `headless (adopted)` / `unknown`. Dead socket files are reaped and dead registry entries pruned (returned as `pruned_sessions`). |

### Streaming — bounded collect windows (3)

MCP tool calls are request/response, so continuous streams are exposed as
**bounded collect windows**: each `follow_*` call gathers events for up to
`duration_ms` (default 2000, capped at 30000) or until `max_events` arrive
(default 200, capped at 1000), then returns them. Call again to keep tailing.
The response shape is `{ok, channel, events, count, elapsed_ms, truncated}`.

| Tool | Description |
|---|---|
| `follow_hex` | Collect live hex-view events from a session. Opens a second connection to the per-session socket, sends `subscribe {channels:["hex"]}`, drains pushed events, then unsubscribes. Args: optional `session_id`, `duration_ms`, `max_events`. |
| `follow_decoder` | Same, on the `decoder` channel — live decoded protocol messages. |
| `follow_traffic` | Collect router/sniffer traffic that arrives *during* the window by incrementally polling the app socket's `router_traffic` command with its `since` cursor (every ~150 ms; there is no push channel for router traffic). Args: optional `duration_ms`, `max_events`. Also returns `next_index` for manual follow-up polling via `router_traffic`. |

### Router / sniffer (8)

App-level tools (no `session_id`) that drive the shared `RouterEngine` — the
serial-to-serial bridge with traffic logging — via the `router_*` command set
on `/tmp/bothwire-app.sock`.

| Tool | Description |
|---|---|
| `router_start` | Bridge two ports and start forwarding + logging. Args: `port_a`, `port_b`, optional `baud` (default 115200; both ports run 8N1, no flow control). |
| `router_stop` | Close both ports and stop forwarding. |
| `router_pause` | Pause forwarding without closing ports (traffic dropped while paused). |
| `router_resume` | Resume forwarding after a pause. |
| `router_emergency_stop` | Immediately halt forwarding and close both ports. |
| `router_status` | `{ok, status}` — state (Idle/Running/Paused/Stopped/Error), per-direction byte counters, port names/configs, modem signals, connection flags. |
| `router_traffic` | Traffic-log entries as `{direction, hex, ascii, length, timestamp, index}`. Optional `since` (only entries with `index >= since`) and `limit` (default 200, max 1000; keeps the *earliest* `limit` entries so cursor polling stays contiguous). Response includes `next_index` — the cursor for the next incremental call. |
| `router_clear` | Clear the traffic log (and the router's hex/decoder stores). |

### App-level (1)

| Tool | Description |
|---|---|
| `app_status` | Whether Bothwire is running, version, session/profile counts. |

## Implemented in v2

- **`direct_connect` / `direct_disconnect`** — see *Headless sessions* above.
  The MCP server can bring up a serial session with no GUI running.
- **Router command set on the app control socket** — `app_control_server.rs`
  now carries an optional `router_engine` handle (`Arc<Mutex<RouterEngine>>`,
  wired by `lib.rs` at startup) and dispatches `router_start`, `router_stop`,
  `router_pause`, `router_resume`, `router_emergency_stop`, `router_status`,
  `router_traffic` (with `since` cursor + `limit`), and `router_clear`. The
  handlers are thin marshalling over the same `RouterEngine` methods the Tauri
  IPC commands use.
- **Streaming tools** (`follow_hex` / `follow_decoder` / `follow_traffic`) —
  implemented as bounded collect windows (see *Streaming* above). For
  hex/decoder this rides the per-session socket's existing
  `subscribe`/`unsubscribe` protocol (`collect_events` in `bothwire_mcp.rs`
  drains the newline-delimited `{"event": ...}` push stream on a dedicated
  connection). Router traffic has no push channel, so `follow_traffic` polls
  `router_traffic` incrementally with its `since` cursor (`collect_traffic`).
  True MCP push notifications (rmcp progress/notification API) remain a
  possible future refinement, but the collect-window model composes cleanly
  with agent loops and can't hang the server.

## Test plan

This test plan assumes:
- Bothwire app (Tauri build) or `bothwire direct /dev/pts/XX` is running.
- `bothwire-mcp` is installed and configured for Claude Code / Claude Desktop as above.
- For loopback: a `socat -d -d pty,raw,echo=0 pty,raw,echo=0` pair, or a USB-serial adapter with TX-RX jumpered.

Work through each row with the agent. **Expected output is the shape of the JSON payload, not exact bytes.** The agent should be able to drive each call unassisted once prompted ("list serial ports", "connect to /dev/pts/4 at 9600 baud", etc.).

### What is automated (gh #316)

`src-tauri/tests/mcp_stdio.rs` drives the real `bothwire-mcp` over stdio, with the app down and
every socket, registry and config path in a per-test temp dir. The workflow tests run against
`e2e/fake-device.py` (gh #314) on a pty and grade from the device's own oracle; they are
**Linux-only** (`serialport` can't open a macOS pty), the rest run on every runner.

| Section | Automated | Still manual |
|---|---|---|
| Contract (no section below) | `tools/list` schema snapshots for `core` and `full` (`tests/snapshots/mcp_stdio__*_tools_list.snap`), the `core` schema budget, and a missing-arg and wrong-type call for every required argument of every tool, generated from the schema | — |
| 1 — Discovery + lifecycle | rows 2, 3, 7 headless: `ports_list`, `sessions_list`, `session_disconnect` | the GUI rows: `app_status` with the app up, `serial_connect` into the app, `session_select` |
| 2 — Data I/O | rows 1–6 against a headless session: text and hex `serial_send`, `wait_for` match and timeout, raw buffer, `session_info` byte counters; all 256 byte values, a large reply in capped pieces, new data only and the baud check on a reused session (gh #363) | — |
| 3 — Modem signals | — | all (a pty has no modem lines) |
| 4 — Hex view | rows 1–2: `hex_dump` direction tags and bytes, `hex_clear`; a large dump in capped pieces (gh #363) | — |
| 5 — Protocol decoders | rows 1–4: list, enable, decoded `AT+CSQ`, disable | — |
| 6 — Error paths | rows 2–4, plus unknown session ids on every session tool and missing ports on `direct_connect`/`serial_probe`/`serial_connect` | row 1 with a real app |
| 7 — Workflow composability | rows 1–2, headless (`serial_probe` → send → `wait_for` → `hex_dump` → decoders → disconnect) | row 3 |
| 8 — Headless sessions | rows 1–5, including the child process, its socket and its registry entry going away; a port drop after an MCP restart (gh #363) | — |
| 9 — Streaming | — | all |
| 10 — Router / sniffer | — | all (needs the GUI) |
| Error behavior & timeouts | a hung device: `wait_for` returns `timeout` inside `timeout_sec` + 5 s, then the session works once the device is unhung (its control-channel `break`, not the `send_break` tool); a device reset mid-session; two sessions with calls in flight at once | the wedged-app pre-flight against a real app |

The two tests that pinned gh #328 and gh #329 while those were open now run with the rest.

A deliberate schema change fails the snapshot tests until it is accepted: re-run with
`INSTA_UPDATE=always cargo test --test mcp_stdio` (or `cargo insta review`) and commit the
updated `.snap` files with the change.

### Section 1 — Discovery + lifecycle

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Is Bothwire running?" | `app_status` | `ok: true`, `running: true`, version string returned. |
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
| 1 | "Send 'hello\n' to the session." | `serial_send` (text) | `ok: true`. Receiving end sees `hello\n`. |
| 2 | "Send the bytes DE AD BE EF." | `serial_send` with `hex: true` | Receiving end sees 4 bytes `0xDE 0xAD 0xBE 0xEF`. |
| 3 | From the receiving side, send `PING\n`. On the MCP side: "Wait for 'PING' with a 3-second timeout." | `serial_receive` with `wait_for: "PING"` | `ok: true`, buffer contains the matched data. |
| 4 | "Wait for 'NEVER' with a 2-second timeout" (with no input). | `serial_receive` | `ok: false, error: "timeout"`, with what did arrive in `buffer`. |
| 5 | "Show me everything received so far." | `serial_receive` with `cursor: 0` | Returns the RX bytes from the start, in pieces if there are more than `max_bytes`. |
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
| 1 | Stop Bothwire. "Is it running?" | `app_status` | `{"ok": false, "error": "Socket not found at /tmp/bothwire-app.sock. Is Bothwire running?"}`. |
| 2 | Restart Bothwire (no active session). "Send 'hi'." | `serial_send` | `{"ok": false, "error": "No active session; pass session_id"}`. |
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

These work with **no Bothwire app running** — `direct_connect` shells out to the
`bothwire` CLI. Needs a loopback or USB-serial port (or a `socat` pty pair).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Open a headless serial session on `/dev/pts/4` at 9600 baud." | `direct_connect` | `{"ok": true, "session_id": "...", "pid": N, "socket": "..."}`. A `bothwire` process is now running. |
| 2 | "Send `AT\r\n` to that session and show me what comes back." | `serial_send` → `serial_receive` (with the returned `session_id`) | Per-session tools work against the headless session id. |
| 3 | "Open a headless session on a port that doesn't exist." | `direct_connect` | `{"ok": false, "error": "bothwire direct exited before reporting a session id: Error: ..."}` (child reaped, nothing tracked). |
| 4 | "Stop the headless session." | `direct_disconnect` | `{"ok": true, "stopped": true}`. The `bothwire` child process is gone. |
| 5 | "Stop session 'bogus'." | `direct_disconnect` | `{"ok": false, "error": "No headless session 'bogus' is tracked by this MCP server"}`. |

### Section 9 — Streaming (bounded collect windows)

Pre-req: a loopback pair with a session open, and something generating traffic
on the far end (`while true; do echo tick; sleep 0.2; done > /dev/pts/N`).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Watch the hex view for 3 seconds and show me what arrives." | `follow_hex` (`duration_ms: 3000`) | `{ok: true, channel: "hex", events: [...], count > 0}`; each event has offset/hex/ascii/direction. Returns at ~3 s. |
| 2 | "Collect at most 5 hex events." | `follow_hex` (`max_events: 5`) | Returns as soon as 5 events arrive, `truncated: true`. |
| 3 | "Enable the AT decoder, then watch decoded messages for 5 seconds while I send `AT\r\n` from the far end." | `decoder_enable` → `follow_decoder` | Decoded AT events in `events`. |
| 4 | "Follow hex on a session that doesn't exist." | `follow_hex` (`session_id: "bogus"`) | `{ok: false, error: "Socket not found ..."}` — no hang. |
| 5 | Ask for an absurd window ("watch for 10 minutes"). | `follow_hex` | Window is capped at 30 s — returns by then. |

### Section 10 — Router / sniffer

Pre-req: two serial ports (two `socat` pty pairs or two USB-serial adapters)
plus endpoints generating traffic.

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "What's the router state?" | `router_status` | `{ok: true, status: {state: {state: "Idle"}, ...}}`. |
| 2 | "Bridge /dev/pts/4 and /dev/pts/6 at 9600 baud." | `router_start` | `ok: true`; `router_status` shows `Running`, both ports connected. |
| 3 | "Start the router with the same port on both sides." | `router_start` | `{ok: false, error: "Port A and Port B must be different"}`. |
| 4 | Generate traffic on side A. "Show me the router traffic." | `router_traffic` | Entries with direction `A→B`, hex + ASCII, monotonic `index`; `next_index` present. |
| 5 | "Show only traffic newer than the last call." | `router_traffic` (`since: next_index`) | Only new entries (or empty). |
| 6 | "Watch the bridge for 5 seconds and report what crossed." | `follow_traffic` | Only entries that arrived during the window; `count`/`truncated` consistent. |
| 7 | "Pause the router." Generate traffic. "Resume." | `router_pause`, `router_resume` | While paused, traffic is not forwarded/logged; resumes cleanly. |
| 8 | "Emergency stop." | `router_emergency_stop` | `ok: true`; `router_status` state `Stopped`, ports disconnected. |
| 9 | "Clear the traffic log." | `router_clear` | `router_traffic` returns empty, `entry_count` 0. |
| 10 | (GUI not running) any `router_*` call | e.g. `router_status` | `{ok: false, error: "Bothwire isn't running ..."}` steering to the headless tools. Against an app built without wiring: `"Router engine not available"`. |

### Known limitations / expected failures

- **Streaming is windowed, not push**: `follow_*` tools collect for a bounded
  window (max 30 s / 1000 events) and return; the agent re-calls to keep
  tailing. There is no persistent push-stream over MCP yet.
- **`follow_traffic` is poll-based** (~150 ms granularity): entries are
  timestamped by the router, so no data is lost between polls, but delivery is
  not real-time.
- **Router is app-level**: `router_*` tools need the Bothwire GUI app running
  (the headless `bothwire direct` session has no router engine).
- **`wait_for` windows from the last send or match** (gh #328, fixed): `serial_receive`'s
  and `serial_probe`'s `wait_for` match only data past the session's last send and last
  match, so the previous command's prompt no longer ends the wait for this one's. The window
  opens at the send rather than at the `serial_receive` call on purpose: a fast device has
  usually answered before the agent's next call arrives, and that answer must still count.
  Two consequences: a wait with no send since the last match (say, for a boot log after a
  reset) sees everything after that match, and data that arrived before the session's first
  send or match counts too. The CLI's `bothwire receive --wait-for` and the Python client still
  match anywhere in the buffer — they don't send `new_only`.
- **Argument errors name the argument; tool failures set `isError`** (gh #329, fixed): a
  wrongly typed argument used to read only ``invalid type: integer `5`, expected a string``,
  and a tool's own failure (`{"ok": false, ...}`) went out with `isError: false`. bothwire-mcp
  now parses arguments with its own extractor (a stand-in for rmcp's `Parameters<T>`) that
  prefixes the argument's name, and marks every `ok: false` result `isError: true`. That
  includes a `serial_receive` `wait_for` timeout, whose body still carries what arrived;
  `serial_probe` reports no match as `matched: false`, a result rather than a failure.

### Error behavior & timeouts (v3, gh #164 / #166)

- **"Not running" is detected and actionable**: both a missing socket and a
  stale socket file with no listener (`ECONNREFUSED` — the app crashed or
  quit) map to a message that steers the agent to `serial_probe` /
  `direct_connect` / `sessions_discover`. Connecting never mutates the
  filesystem (on macOS `ECONNREFUSED` can also mean backlog-full on a live
  server); `sessions_discover` reaps a session socket file only after
  confirming nothing is behind it, and the app socket self-heals on the next
  app start (`bind` clears the stale file).
- **Liveness pre-flight (app socket only)**: every app command is preceded by
  a ~500 ms `app_status` round-trip on a fresh connection, so a *wedged* app
  (accepts, never replies) fails each call in ~0.5 s with a "looks wedged"
  diagnosis instead of the full request timeout. This is safe because the app
  server handles clients on a thread each. Session sockets get **no**
  pre-flight — the per-session server is single-client and pause-gated, so a
  busy (long `wait_for`) or paused session would be misdiagnosed; instead, a
  session command that times out gets a "busy, paused, or wedged" diagnosis
  appended, and `sessions_discover` reports such sessions as
  `unresponsive (busy, paused, or wedged)` rather than dead.
- **Request ceiling**: 10 s per command by default, overridable with the
  `BOTHWIRE_MCP_TIMEOUT_SECS` env var. Tool surface size is set by
  `BOTHWIRE_MCP_TOOLS` (`core` default / `full`) — see "Tool profile" below. `serial_receive` / `serial_probe` with
  `wait_for` automatically extend the socket deadline past `timeout_sec`
  (plus 5 s grace), so long waits are no longer cut off at 10 s
  (`timeout_sec` itself is clamped to 120 s).
- **Killing adopted sessions is identity-checked**: `direct_disconnect` on a
  session adopted from the registry verifies the pid still runs bothwire before
  signalling (a recycled pid is never killed — the stale record is pruned
  instead), sends SIGINT for a clean shutdown (escalating to SIGKILL), and
  removes the registry entry only once the process is confirmed gone.

## Implementation notes

- Binary: `bothwire-ui/src-tauri/src/bin/bothwire_mcp.rs` (single file, including tests).
- Uses `rmcp 1.5` with `#[tool_router]` + `#[tool]` macros, `stdio` transport, tokio multi-thread runtime.
- Socket helper (`send_socket_command`) lives inline — intentionally duplicated from `bin/bothwire.rs` to keep the MCP binary independent of the main CLI. If the two drift, fix both.
- Unit tests (`src/bin/bothwire_mcp.rs::tests`) use a fake Unix socket listener that captures the request and replies with a canned response. These don't need the Bothwire app. The headless-session tests use a tiny throwaway shell script as a stand-in for the `bothwire` binary (`BOTHWIRE_BIN` override), so they exercise the spawn/parse/kill path without serial hardware.
- **Test-only env overrides.** Alongside `BOTHWIRE_BIN` and `BOTHWIRE_MCP_REGISTRY`, `app_socket()` honours **`BOTHWIRE_MCP_APP_SOCKET`** (gh #177). Production never sets it; the tests point it at a fake app server — or at an address nothing serves — so the app-facing paths (`health`, the app pre-flight, `serial_connect`'s headless fallback) are deterministic instead of depending on whichever real Bothwire happens to be running on the machine. Tests that set it hold `APP_SOCKET_LOCK`; lock order where several are needed is `BOTHWIRE_BIN_LOCK` → `APP_SOCKET_LOCK` → `TIMEOUT_ENV_LOCK`.
- The **stdio handshake itself** is covered by an integration test, `src-tauri/tests/mcp_stdio.rs`: it spawns the built binary, speaks newline-delimited JSON-RPC (`initialize` → `notifications/initialized` → `tools/list`), and asserts the tool count per profile, unique names, and that every tool carries a description and an object input schema. This is the direct regression test for the "`bothwire ✘ Failed to connect`, zero tools" symptom — **bump the count assertion when adding or removing a `#[tool]`.** The same file pins the tool contract (gh #316) — schema snapshots, the `core` budget, error shapes, and the golden workflows; see "What is automated" in the test plan.
- `src-tauri/tests/direct_lifecycle.rs` (Linux-only, PTY-backed) drives the real `bothwire direct` binary: it must exit *successfully* and unlink its session socket on SIGTERM/SIGHUP/SIGINT — the `ctrlc` `termination` feature (gh #172) in action rather than by inspection — and it must survive a supervisor that stops reading its stdout. Two ordering rules in `run_direct` follow from that and must be kept: the signal handler is installed **before** anything is announced (a supervisor can stop the session the instant it reads the `Session:` line), and the announcements use best-effort `writeln!`, never `println!` — `read_session_id` drops its pipe handle after the first line, and `println!` panics on the resulting EPIPE.
- `direct_connect`/`direct_disconnect` track child processes in `DirectRegistry` (an `Arc`-shared map of `session_id → TrackedSession {record, Option<Child>}`, mirrored to `~/.config/bothwire/mcp-sessions.json` on every change). Startup is detected by reading the child's stdout `Session:` line on a worker thread with an `mpsc::recv_timeout` ceiling (`DIRECT_STARTUP_TIMEOUT`, 10s); on failure the child is killed and its stderr surfaced. On MCP startup, persisted records are adopted with `child: None` and stopped by pid (`kill_adopted_pid`: SIGINT — which `bothwire direct` traps for a clean shutdown — escalating to SIGKILL; `taskkill /T /F` with its exit status checked on Windows) after a `pid_identity` check so a recycled pid is never killed; `sessions_discover` prunes an adopted entry only after `pid_alive` confirms the process is gone (never on a socket probe alone), so a just-spawned or merely-busy child can't be dropped.
- `serial_probe` (`run_serial_probe`) = reuse-scan (probe every UUID-named session socket for a matching connected port) → else `spawn_direct_session` → `probe_io` (note where the data starts, optional send, `wait_for` or a timed window, then one bounded `read` from there; nothing is cleared) → auto-teardown of what it opened. `wait_for` timing out is reported as `matched: false`, not an error. Session-socket scans filter on UUID-shaped names (`looks_like_session_id`) so unrelated `bothwire-*` sockets are never probed.
- Reads go through the per-session socket's `read` command (`run_serial_receive`, `probe_io`) and `hex_dump` with a `max_bytes` (`run_hex_dump`), both described in [PythonScriptingBridge.md](PythonScriptingBridge.md#reading-exact-bytes). The bytes come from a bounded ring, `src/receive_buffer.rs`. `ReadPositions` remembers how far reads without a `cursor` have got; it is in memory only.
- `follow_hex`/`follow_decoder` use `collect_events` (in `bothwire_mcp.rs`): a dedicated connection that sends `subscribe`, drains newline-delimited events, then sends a best-effort `unsubscribe` and closes (disconnecting also tears the subscription down server-side). `follow_traffic` uses `collect_traffic`: an incremental `router_traffic` poll loop seeded by a cursor probe (`since: u64::MAX` returns no entries but reports `next_index`). Both run under `tokio::task::spawn_blocking` so long windows don't stall the async runtime. Windows are clamped by `follow_window` (30 s / 1000 events hard caps).
- **Deadlines are enforced with a reader thread + `mpsc::recv_timeout`, never socket read timeouts** — `LocalStream::set_read_timeout` is a documented no-op on Windows (named pipes via the `interprocess` crate have no per-read timeout), so a timeout-based read loop blocks forever on a quiet pipe. `spawn_line_reader` owns the blocking `read_line` loop on a dedicated thread and forwards lines over a channel; `collect_events` and `send_socket_command` (10 s per-request ceiling) only ever block in `recv_timeout` against the remaining deadline. Keep this pattern for any future read-with-deadline code in the MCP server.
- **Windows split-half gotcha**: `into_split` halves of a named pipe share one handle — the connection only closes once *both* halves drop, so dropping just the send half does **not** EOF the peer (unlike Unix, where `LocalWriter::shutdown` is a real `SHUT_RDWR`). Two consequences baked into the code: (1) `send_socket_command` never splits — the whole stream moves into the one-shot reader thread, which drops it (a real close) after reading the response; (2) `collect_events` teardown drops its channel receiver *first*, then sends `unsubscribe` — the server's `{"ok":true}` response is the line that makes the reader thread's send fail, exit, and release its RecvHalf. Test fakes must likewise close server-side (after answering `unsubscribe`) rather than wait on client EOF, and every socket test runs under a 30 s `with_watchdog` so a regression fails fast instead of stalling CI.
- The `router_*` tools are thin `send_app_cmd` wrappers over the router command family in `app_control_server.rs`, which holds an optional `Arc<Mutex<RouterEngine>>` (`AppControlDeps.router_engine`; `None` yields a clear "Router engine not available" error).
- Otherwise does **not** modify the existing CLI — the app-side change is the additive router command set on the control socket.


## Tool profile — `BOTHWIRE_MCP_TOOLS` (gh #261)

The server advertises **23 tools by default** (`core`), not all 34.

This is about *reachability*, not features. The full surface's schema is ~18,300 chars
(~4,600 tokens), which is enough for a harness to defer the server: the agent then sees tool
names with no schemas and has to spend a search round-trip before it can call anything. `bash` is
always resident, so the raw `stty` / `dd` / pyserial path wins that comparison before merit
enters into it — which is the behaviour epic #168 exists to stop. It was never a latency
problem; measured over stdio, `ports_list` answers in ~1 ms.

| profile | tools | schema | contents |
|---|---|---|---|
| `core` (default) | 23 | ~12,900 chars (~3,200 tokens) | serial, session, hex, decoder, health |
| `full` | 34 | ~18,300 chars (~4,600 tokens) | adds `router_*` (8) and `follow_*` (3) |

Set it in the MCP server config when you need the serial-to-serial bridge or the streaming
collectors:

```json
{ "command": "/usr/local/bin/bothwire-mcp", "env": { "BOTHWIRE_MCP_TOOLS": "full" } }
```

An unrecognised value warns on stderr and falls back to `core` — a typo in a config should not
leave an agent with no serial tools at all.

## Behaviour with the app down (gh #261)

`serial_connect` already fell back to a headless session (gh #167) and stale-socket errors
already steered to `serial_probe` (gh #164), but `sessions_list` and `app_status` still returned
a bare error. An agent that opens with `sessions_list` — a natural first call — got an error on
call one, which is precisely when it defects to bash.

Both now degrade instead:

- `sessions_list` falls back to `discover_sessions()` and returns the live headless sessions,
  with `app_running: false` and a note saying where they came from.
- `app_status` returns `{"ok": true, "app": {"running": false, "reason": …}, "sessions": [...]}`, so
  "is anything alive?" is answerable in one call.

Only "nothing is listening" degrades. A timeout, a wedged app, or a parse failure still surfaces
as an error — those are different problems, and hiding them would make them harder to find.
