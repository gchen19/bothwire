# MCP server: how it works and how it is tested

For contributors. The user guide is [../MCP-Server.md](../MCP-Server.md). Issue
numbers (gh #N) refer to this repository.

`bothwire-mcp` has no serial code. It translates tool calls into the
newline-delimited JSON protocol that the app and every session already serve on
local sockets (`/tmp/bothwire-app.sock` and `/tmp/bothwire-<session-id>.sock`,
named pipes on Windows). To open a port without the app it runs
`bothwire direct` as a child process. The session protocol is described in
[../PythonScriptingBridge.md](../PythonScriptingBridge.md).

## What is automated

`src-tauri/tests/mcp_stdio.rs` drives the real `bothwire-mcp` over stdio, with the app down and
every socket, registry and config path in a per-test temp dir. The workflow tests run against
`e2e/fake-device.py` (gh #314) on a pty and grade from the device's own oracle; they are
**Linux-only** (`serialport` can't open a macOS pty), the rest run on every runner.

| Section | Automated | Still manual |
|---|---|---|
| Contract | the exact tools of `basic` and `full`, their schema snapshots (`tests/snapshots/mcp_stdio__*_tools_list.snap`), the schema budget of `basic`, the warning for an unknown tier, and a missing-arg and wrong-type call for every required argument of every tool, generated from the schema | — |
| 1 — Discovery + lifecycle | rows 2, 3, 7 headless: `serial_open`, `sessions_list`, `serial_close` | the GUI rows: `health` with the app up, `serial_open` into the app, `session_select` |
| 2 — Data I/O | rows 1–8 against a headless session: `serial_command`, text and hex `serial_send`, `wait_for` match and timeout, `listen_sec`, raw buffer, `session_info` byte counters; all 256 byte values, a large reply in capped pieces, new data only and the settings check on an open port (gh #363, #414) | — |
| 3 — Modem signals | — | all (a pty has no modem lines) |
| 4 — Hex view | rows 1–2: `hex_dump` direction tags and bytes, `hex_clear`; a large dump in capped pieces (gh #363) | — |
| 5 — Protocol decoders | rows 1–4: list, enable, decoded `AT+CSQ`, disable | — |
| 6 — Error paths | rows 2–4, plus unknown session ids on every session tool and a missing port on `serial_open` | row 1 with a real app |
| 7 — Workflow composability | rows 1–2, headless (open → command → send → `wait_for` → `hex_dump` → decoders → close) | row 3 |
| 8 — Headless sessions | rows 1–5, including the child process, its socket and its registry entry going away; a port drop after an MCP restart (gh #363); `serial_open` on an unplugged port (gh #414) | — |
| 9 — Streaming | — | all |
| 10 — Router / sniffer | — | all (needs the GUI) |
| Error behavior & timeouts | a hung device: `wait_for` returns `timeout` inside `timeout_sec` + 5 s, then the session works once the device is unhung (its control-channel `break`, not the `send_break` tool); a device reset mid-session; two sessions with calls in flight at once | the wedged-app pre-flight against a real app |

A deliberate schema change fails the snapshot tests until it is accepted: re-run with
`INSTA_UPDATE=always cargo test --test mcp_stdio` (or `cargo insta review`) and commit the
updated `.snap` files with the change.

## Manual test plan

Run this before a release, or when you change a tool that has no automated test.
You need the app or a `bothwire direct` session, `bothwire-mcp` configured in an
MCP client, and either a USB serial adapter with TX and RX joined or, on Linux, a
`socat -d -d pty,raw,echo=0 pty,raw,echo=0` pair. (On macOS the serial library
cannot open a pty.) Set `BOTHWIRE_MCP_TOOLS=full`; only section 7 is also worth a
run with `basic`.

Give the agent the prompt and compare the shape of the JSON, not the exact text.

### Section 1 — Discovery + lifecycle

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Is Bothwire running?" | `health` | `ok: true`, `app.running: true`, the version in `app.status`. |
| 2 | "List the serial ports on this host." | `serial_open` without a port, or `ports_list` | Array of port objects; at least the expected `socat` or USB-serial device visible. |
| 3 | "Show me every open session." | `sessions_list` | Array (possibly empty). |
| 4 | "Open a serial connection to `/dev/pts/4` at 9600 baud." | `serial_open` | Returns `{"ok": true, "session_id": "...", "mode": "app"}`. |
| 5 | "List sessions again." | `sessions_list` | New session visible with matching port + baud. |
| 6 | "Make that session the active one." | `session_select` | `ok: true`. UI sidebar highlight moves (verify by eye). |
| 7 | "Close the session." | `serial_close` | `ok: true`. Session disappears from `sessions_list`. |

### Section 2 — Data I/O

Pre-req: a loopback pair. Open sessions on both ends (the MCP agent on one, `screen` or raw `cat` on the other — or open two MCP sessions at once).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Send 'hello\n' to the session." | `serial_send` (text) | `ok: true`. Receiving end sees `hello\n`. |
| 2 | "Send the bytes DE AD BE EF." | `serial_send` with `hex: true` | Receiving end sees 4 bytes `0xDE 0xAD 0xBE 0xEF`. |
| 3 | From the receiving side, send `PING\n`. On the MCP side: "Wait for 'PING' with a 3-second timeout." | `serial_read` with `wait_for: "PING"` | `ok: true`, buffer contains the matched data. |
| 4 | "Wait for 'NEVER' with a 2-second timeout" (with no input). | `serial_read` | `ok: false, error: "timeout"`, with what did arrive in `buffer`. |
| 5 | "Show me everything received so far." | `serial_read` with `cursor: 0` | Returns the RX bytes from the start, in pieces if there are more than `max_bytes`. |
| 6 | "Show me session info." | `session_info` | Reports `bytes_received > 0` and `bytes_sent > 0`. |
| 7 | "Listen for 5 seconds." Send something from the far end meanwhile. | `serial_read` with `listen_sec: 5` | Returns after 5 s with what was sent. |
| 8 | On a device with a shell: "Run `version`." | `serial_command` | `reply` is that command's output only. |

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
| 1 | Stop Bothwire. "Is it running?" | `health` | `ok: true`, `app.running: false` with an `error`, and the background sessions in `sessions`. |
| 2 | Restart Bothwire (no session open). "Send 'hi'." | `serial_send` | `ok: false` with an error that says no session is open. |
| 3 | "Call modem_set with signal='dcd'." | `modem_set` | `{"ok": false, "error": "Unknown signal 'dcd' (expected 'dtr' or 'rts')"}`. |
| 4 | "Close session 'does-not-exist'." | `serial_close` | `ok: false` with "Closed nothing". |

### Section 7 — Workflow composability

These verify the agent can chain tool calls to accomplish a task.

| # | Agent prompt | Expected tool chain |
|---|---|---|
| 1 | "Connect to the first available USB serial port at 115200 baud and send `AT\r\n`, then tell me what came back in the next 2 seconds." | `serial_open` twice → `serial_command` |
| 2 | "Enable every decoder this session supports, send `AT+CSQ\r\n`, then show me any decoded responses." | `decoder_list` → `decoder_enable` (per id) → `serial_send` → `decoder_messages` |
| 3 | "Write a summary of what's on port X: list open sessions, pick the one connected to X, and report its byte counters and modem state." | `sessions_list` → `session_info` → `modem_status` |

### Section 8 — Headless sessions (no GUI)

These work with **no Bothwire app running** — `serial_open` shells out to the
`bothwire` CLI. Needs a loopback or USB-serial port (or a `socat` pty pair).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Open a headless serial session on `/dev/pts/4` at 9600 baud." | `serial_open` | `{"ok": true, "mode": "headless", "session_id": "...", "pid": N, "socket": "..."}`. A `bothwire` process is now running. |
| 2 | "Send `AT\r\n` to that session and show me what comes back." | `serial_command` | Per-session tools work against the headless session id. |
| 3 | "Open a headless session on a port that doesn't exist." | `serial_open` | `{"ok": false, "error": "bothwire direct exited before reporting a session id: Error: ..."}` (child reaped, nothing tracked). |
| 4 | "Stop the headless session." | `serial_close` | `{"ok": true, "closed": true}`. The `bothwire` child process is gone. |
| 5 | "Stop session 'bogus'." | `serial_close` | `ok: false` with an error that names the session. |

### Section 9 — Streaming (bounded collect windows)

Pre-req: a loopback pair with a session open, and something generating traffic
on the far end (`while true; do echo tick; sleep 0.2; done > /dev/pts/N`).

| # | Agent prompt | Tool(s) used | Pass criteria |
|---|---|---|---|
| 1 | "Watch the hex view for 3 seconds and show me what arrives." | `follow_hex` (`duration_ms: 3000`) | `{ok: true, channel: "hex", events: [...], count > 0}`; each event has offset/hex/ascii/direction. Returns at ~3 s. |
| 2 | "Collect at most 5 hex events." | `follow_hex` (`max_events: 5`) | Returns as soon as 5 events arrive, `truncated: true`. |
| 3 | "Enable the AT decoder, then watch decoded messages for 5 seconds while I send `AT\r\n` from the far end." | `decoder_enable` → `follow_decoder` | Decoded AT events in `events`. |
| 4 | "Follow hex on a session that doesn't exist." | `follow_hex` (`session_id: "bogus"`) | `ok: false` with an error; no hang. |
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

## Behaviour that is on purpose

- **`wait_for` starts at the last send or match**, not at the call. A fast device
  has usually answered before the agent's next call arrives, and that answer must
  count. A wait with no send since the last match, for example for a boot log
  after a reset, sees everything after that match (gh #328). It also has to end
  after what the server has already returned to the agent (`not_before`, gh #414):
  `serial_command` without `expect` ends without a match, and its prompt must not
  end the next wait.
  `bothwire receive --wait-for` sends `since_send`: it starts at the last send, and
  a match does not move it (gh #408). The Python client sends neither, and matches
  anywhere in the buffer. A send is one by any client, or by the app: typing, a
  macro, a file.
- **The app's absence is no error.** With the app closed, `serial_open` opens a
  background session, and `sessions_list` and `health` answer from the session
  sockets, so an agent's first call works. An app that is there and does not answer
  is named, in `app_error` or `app.error`: hiding it would make it harder to find
  (gh #261). An app that answers and refuses to open a port is the answer; there is
  no second try behind its back.
- **App commands are checked first.** Each is preceded by an `app_status` round
  trip of about 500 ms, so a hung app fails quickly. Session sockets are not
  checked, because a paused session would look hung (gh #166).
- **Connecting never deletes a socket file.** On macOS `ECONNREFUSED` can also
  mean that a live server's queue is full. Only `sessions_list` and `health` remove a
  session socket, after they have confirmed that nothing is behind it (gh #164).
- **A process is stopped only after its identity is checked.** `serial_close`
  on a session from an earlier server run verifies that the pid is still
  `bothwire`, because pids are reused (gh #165).
- **The default list is short on purpose**, and stays under a size budget that
  `tests/mcp_stdio.rs` enforces (gh #261, #414). The server does not ask a client to
  load its tools up front: that costs every project, so it is the user's choice.
- **`serial_open` returns a background session whose device is gone**, with
  `connected: false`. It takes the port again when the device is back, so a second
  session would be in its way, and closing that one would not free the port (gh #414).
- **`serial_close` needs a `session_id`.** The other tools use the only open session.
  Closing is the one act that must not hit a session of the user's by default.
- **`follow_*` calls end.** MCP calls are request and response, so live data comes
  in windows of at most 30 s or 1000 events. Router traffic has no push channel;
  `follow_traffic` polls it about every 150 ms, and loses nothing between polls.

## Implementation notes

- Binary: `bothwire-ui/src-tauri/src/bin/bothwire_mcp.rs` (single file, including tests).
- Uses the `rmcp` crate with `#[tool_router]` + `#[tool]` macros, `stdio` transport, tokio multi-thread runtime.
- Socket helper (`send_socket_command`) lives inline — intentionally duplicated from `bin/bothwire.rs` to keep the MCP binary independent of the main CLI. If the two drift, fix both.
- Unit tests (`src/bin/bothwire_mcp.rs::tests`) use a fake Unix socket listener that captures the request and replies with a canned response. These don't need the Bothwire app. The headless-session tests use a tiny throwaway shell script as a stand-in for the `bothwire` binary (`BOTHWIRE_BIN` override), so they exercise the spawn/parse/kill path without serial hardware.
- **Test-only env overrides.** Alongside `BOTHWIRE_BIN` and `BOTHWIRE_MCP_REGISTRY`, `app_socket()` honours **`BOTHWIRE_MCP_APP_SOCKET`** (gh #177). Production never sets it; the tests point it at a fake app server — or at an address nothing serves — so the app-facing paths (`health`, the app pre-flight, `serial_open`'s headless fallback) are deterministic instead of depending on whichever real Bothwire happens to be running on the machine. Tests that set it hold `APP_SOCKET_LOCK`; lock order where several are needed is `BOTHWIRE_BIN_LOCK` → `APP_SOCKET_LOCK` → `TIMEOUT_ENV_LOCK`.
- The **stdio handshake itself** is covered by an integration test, `src-tauri/tests/mcp_stdio.rs`: it spawns the built binary, speaks newline-delimited JSON-RPC (`initialize` → `notifications/initialized` → `tools/list`), and asserts the tools of each tier, unique names, and that every tool carries a description and an object input schema. **Change the lists when adding or removing a `#[tool]`.** The same file pins the tool contract (gh #316) — schema snapshots, the `basic` budget, error shapes, and the golden workflows; see "What is automated" in the test plan.
- `src-tauri/tests/direct_lifecycle.rs` (Linux-only, PTY-backed) drives the real `bothwire direct` binary: it must exit *successfully* and unlink its session socket on SIGTERM/SIGHUP/SIGINT — the `ctrlc` `termination` feature (gh #172) in action rather than by inspection — and it must survive a supervisor that stops reading its stdout. Two ordering rules in `run_direct` follow from that and must be kept: the signal handler is installed **before** anything is announced (a supervisor can stop the session the instant it reads the `Session:` line), and the announcements use best-effort `writeln!`, never `println!` — `read_session_id` drops its pipe handle after the first line, and `println!` panics on the resulting EPIPE.
- `serial_open`/`serial_close` track child processes in `DirectRegistry` (an `Arc`-shared map of `session_id → TrackedSession {record, Option<Child>}`, mirrored to `mcp-sessions.json` in the config folder on every change). Startup is detected by reading the child's stdout `Session:` line on a worker thread with an `mpsc::recv_timeout` ceiling (`DIRECT_STARTUP_TIMEOUT`, 10s); on failure the child is killed and its stderr surfaced. On MCP startup, persisted records are adopted with `child: None` and stopped by pid (`kill_adopted_pid`: SIGINT — which `bothwire direct` traps for a clean shutdown — escalating to SIGKILL; `taskkill /T /F` with its exit status checked on Windows) after a `pid_identity` check so a recycled pid is never killed; discovery prunes an adopted entry only after `pid_alive` confirms the process is gone (never on a socket probe alone), so a just-spawned or merely-busy child can't be dropped.
- `serial_open` (`run_serial_open`) = reuse-scan (probe every UUID-named session socket for a matching connected port, then compare the settings that were asked for) → else `create_session` in the app → else `spawn_direct_session`. Session-socket scans filter on UUID-shaped names (`looks_like_session_id`) so unrelated `bothwire-*` sockets are never probed.
- `serial_read` and `serial_command` hold one connection for the whole call (`SessionLink`). Every connection is an attach, a hello and a detach in the session's activity log, and waiting for a quiet line looks about 25 times a second.
- Reads go through the per-session socket's `read` command (`read_received`) and `hex_dump` with a `max_bytes` (`run_hex_dump`), both described in [PythonScriptingBridge.md](../PythonScriptingBridge.md#reading-exact-bytes). The bytes come from a bounded ring, `src/receive_buffer.rs`. `ReadPositions` remembers how far reads without a `cursor` have got; it is in memory only.
- `follow_hex`/`follow_decoder` use `collect_events` (in `bothwire_mcp.rs`): a dedicated connection that sends `subscribe`, drains newline-delimited events, then sends a best-effort `unsubscribe` and closes (disconnecting also tears the subscription down server-side). `follow_traffic` uses `collect_traffic`: an incremental `router_traffic` poll loop seeded by a cursor probe (`since: u64::MAX` returns no entries but reports `next_index`). Both run under `tokio::task::spawn_blocking` so long windows don't stall the async runtime. Windows are clamped by `follow_window` (30 s / 1000 events hard caps).
- **Deadlines are enforced with a reader thread + `mpsc::recv_timeout`, never socket read timeouts** — `LocalStream::set_read_timeout` is a documented no-op on Windows (named pipes via the `interprocess` crate have no per-read timeout), so a timeout-based read loop blocks forever on a quiet pipe. `spawn_line_reader` owns the blocking `read_line` loop on a dedicated thread and forwards lines over a channel; `collect_events` and `send_socket_command` (10 s per-request ceiling) only ever block in `recv_timeout` against the remaining deadline. Keep this pattern for any future read-with-deadline code in the MCP server.
- **Windows split-half gotcha**: `into_split` halves of a named pipe share one handle — the connection only closes once *both* halves drop, so dropping just the send half does **not** EOF the peer (unlike Unix, where `LocalWriter::shutdown` is a real `SHUT_RDWR`; on Windows only the server's end can do that). Two consequences baked into the code: (1) `send_socket_command` never splits — the whole stream moves into the one-shot reader thread, which drops it (a real close) after reading the response; (2) `collect_events` teardown drops its channel receiver *first*, then sends `unsubscribe` — the server's `{"ok":true}` response is the line that makes the reader thread's send fail, exit, and release its RecvHalf. Test fakes must likewise close server-side (after answering `unsubscribe`) rather than wait on client EOF, and every socket test runs under a 30 s `with_watchdog` so a regression fails fast instead of stalling CI.
- The `router_*` tools are thin `send_app_cmd` wrappers over the router command family in `app_control_server.rs`, which holds an optional `Arc<Mutex<RouterEngine>>` (`AppControlDeps.router_engine`; `None` yields a clear "Router engine not available" error).
