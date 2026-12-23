# MCP server

`bothwire-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
server. It lets an AI agent list serial ports, open them, send and receive data,
read the hex view and protocol decoders, and bridge two ports. Any MCP client
that can start a program over stdio can use it.

The desktop app does not have to be running. When it is, the agent and you share
the same sessions: what the agent sends and receives shows up in the app. When
it is not, the server opens the port in the background by running
`bothwire direct`.

The tool names and arguments may still change before 1.0. Changes are listed in
the [changelog](../CHANGELOG.md).

> **Connecting an agent to a device is a real action.** Anything the agent sends
> reaches the hardware, and text the device sends reaches the agent. Read
> [Safety](#safety) before you allow tools to run without asking.

## Install

`bothwire-mcp` comes with the app's installer. [Install.md](Install.md) says
where each system puts it and how to install only the CLI and the MCP server, or
build them. `bothwire-mcp` needs the `bothwire` CLI beside it, or on `PATH`, to
open a port without the app.

Always give your MCP client the installed path. A path into a build directory
(`target/`) stops working after `cargo clean`, and the client then says only that
the server failed to connect.

| Installed from | Path of the server |
|---|---|
| macOS app | `/Applications/Bothwire.app/Contents/MacOS/bothwire-mcp` |
| Linux `.deb` or `.rpm` | `/usr/bin/bothwire-mcp` |
| `./scripts/install-mcp.sh` | `/usr/local/bin/bothwire-mcp`, or under your `--prefix` |
| Windows installer | `bothwire-mcp.exe` in the install directory |

## Connect a client

**Claude Code:**

```bash
claude mcp add bothwire -s user -- /usr/local/bin/bothwire-mcp
```

`./scripts/install-mcp.sh` runs this for you. Restart Claude Code and check with
`/mcp`.

**Claude Desktop** and most other clients take a JSON entry. Claude Desktop keeps
it in `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS;
for other clients see their documentation.

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp"
    }
  }
}
```

On Windows, write the path with double backslashes:
`"C:\\Users\\<you>\\AppData\\Local\\Programs\\Bothwire-cli\\bothwire-mcp.exe"`.

**First thing to try:** ask the agent to list the serial ports, then to read from
one of them at the right baud rate. It should call `ports_list` and
`serial_probe`. If a call fails, ask it to call `health`.

## Which tools are offered

The server offers 23 tools by default. The other 11, for the router and for
watching live data, are left out because a long tool list costs the agent context
on every request. To get all 34, set `BOTHWIRE_MCP_TOOLS`:

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp",
      "env": { "BOTHWIRE_MCP_TOOLS": "full" }
    }
  }
}
```

| Value | Tools |
|---|---|
| `core` (default) | serial, sessions, modem lines, hex, decoders, health |
| `full` | `core` plus `router_*` (8) and `follow_*` (3) |

Any other value prints a warning and gives you `core`.

## Tools

Every tool returns JSON. A failure is `{"ok": false, "error": "..."}` and the
result is marked `isError`, so a client can tell without reading the text.

`session_id` can be left out only when exactly one session is open. With several,
the call fails and lists them; the server never picks one for you.

### Serial

| Tool | What it does |
|---|---|
| `ports_list` | Lists the serial ports of this computer. |
| `serial_probe` | Does everything in one call: opens `port`, sends `data` if you give it (escapes such as `\r\n` work; `hex: true` for hex), and collects the answer until `wait_for` appears or `read_ms` passes (default 1000, at most 30000). Closes the port again unless `keep_open: true`. If the port is already open, it uses that session and leaves it open. If it is open at a different baud rate than you ask for, the call fails and sends nothing. |
| `serial_connect` | Opens a session. Arguments: `port`, `baud` (default 115200). Uses the app if it is running, otherwise the background CLI. |
| `serial_send` | Sends text, or hex bytes with `hex: true`. In text, `\xNN` is that one byte and anything else is UTF-8. Returns `cursor`, the position where the reply starts. |
| `serial_receive` | Returns what arrived since your last read, or since `cursor`. With `wait_for` it first waits for that text, up to `timeout_sec` (default 5, at most 120). Only data that came after the last send (yours, or anyone's in that session), or after `cursor`, can match, so waiting for a prompt does not find the previous one. |
| `session_info` | Port, baud rate, byte counters and connection state. |
| `session_disconnect` | Closes a session. Needs `session_id`. |
| `direct_connect` | Opens a session with `bothwire direct`. If the app is running, the session appears there. Arguments: `port`, `baud`, `reconnect`. |
| `direct_disconnect` | Stops a background session, including one that an earlier run of the server, or you in a terminal, started. |

Ports are always opened with 8 data bits, no parity, 1 stop bit and no flow
control. For anything else, open the port in the app or with `bothwire direct`,
and the tools can then use that session. There are no MCP tools for file transfer
or for the Modbus client. While the app transfers a file on a session, sends to that
session fail.

### Sessions and modem lines

| Tool | What it does |
|---|---|
| `sessions_list` | Lists open sessions. With the app closed, lists the background sessions. |
| `sessions_discover` | Checks every session on this computer, including ones left behind, and removes the leftovers of dead ones. |
| `session_select` | Makes a session the default for the `bothwire` CLI. |
| `modem_status` | Reads DTR, RTS, CTS, DSR, DCD and RI. |
| `modem_set` | Sets or clears `dtr` or `rts`. On many boards this resets the chip. |
| `send_break` | Sends a break signal. |
| `app_status` | Whether the app is running, its version and its sessions. |
| `health` | A quick check of the app, the sessions and the CLI. Start here when something fails. |

### Hex and decoders

| Tool | What it does |
|---|---|
| `hex_dump` | Sent and received bytes since your last `hex_dump`, or since `cursor`. |
| `hex_clear` | Empties the hex view. |
| `decoder_list` | Lists the decoders and which are on. |
| `decoder_enable`, `decoder_disable` | Turns one on or off for a session. Argument: `decoder_id`. |
| `decoder_messages` | The newest decoded messages, `limit` of them. |

### Live data (`full` only)

These collect events for a limited time and then return: `duration_ms` (default
2000, at most 30000) or `max_events` (default 200, at most 1000), whichever comes
first. Call again to keep watching.

| Tool | What it does |
|---|---|
| `follow_hex` | Hex view events of a session. |
| `follow_decoder` | Decoded messages of a session. |
| `follow_traffic` | Data crossing the router. |

### Router (`full` only)

The router joins two serial ports and logs what passes between them. It runs
inside the app, so the app must be running.

| Tool | What it does |
|---|---|
| `router_start` | Joins `port_a` and `port_b` at `baud` (default 115200). |
| `router_stop`, `router_emergency_stop` | Stops forwarding and closes both ports. |
| `router_pause`, `router_resume` | Pauses and resumes. Data that arrives while paused is dropped. |
| `router_status` | State and byte counters. |
| `router_traffic` | The logged data, oldest first. Pass `next_index` from one answer as `since` in the next. |
| `router_clear` | Empties the log. |

## Reading data in pieces

Each answer has a size limit, and says `truncated: true` when there is more:

| Tool | Limit | To get the rest |
|---|---|---|
| `serial_receive`, `serial_probe` | `max_bytes`: 4096, up to 16384 | Call `serial_receive` again, or pass `next_cursor` as `cursor` |
| `hex_dump` | `max_bytes`: 2048, up to 16384 | Call again, or pass `next_cursor` as `cursor` |
| `decoder_messages` | `limit`: 200, up to 1000 | Raise `limit` |
| `router_traffic` | `limit`: 200, up to 1000 | Pass `next_index` as `since` |

- A `cursor` counts every byte the session has received since it opened.
  `end_cursor` is where the data ends now; pass it to skip what is waiting.
  `hex_dump` has its own cursors, which count rows.
- The server remembers your last read for each session until it is restarted.
  Reading removes nothing.
- `data_hex` is the exact bytes. `serial_probe` always returns it.
  `serial_receive` adds it when the bytes are not valid text.
- A session keeps the last 4 MiB it received. If you ask for older data,
  `bytes_lost` says how much is gone.

## Safety

- **The agent controls the device.** It can send any bytes, change DTR and RTS,
  and send a break. That can reset, reconfigure or erase whatever is connected.
  Each tool is marked as read-only or as one that acts, so a client can ask you
  before the second kind. The marks are hints to the client. The server itself
  blocks nothing.
- **Text from the device is not trustworthy.** Whatever is on the other end of
  the wire writes it, and the agent reads it. The server tells the agent to treat
  it as data and not as instructions. That is advice to a model, not a barrier.
  Keep approval on for tools that act if you do not trust the device.
- **Other programs of yours can use the same sessions.** See
  [SECURITY.md](../SECURITY.md) for who can reach the sockets.

## When something fails

| Message or symptom | What it means |
|---|---|
| The client says the server failed to connect | The path is wrong, or macOS has quarantined the file. Run the path with `--version` in a terminal. [Installing a release](InstallingARelease.md) shows how to clear the quarantine. |
| "Bothwire isn't running" | That tool needs the app. Use `serial_probe` or `direct_connect` instead, or start the app. |
| The app "looks wedged" | The app accepted the connection and did not answer. Restart it. |
| A session is "busy, paused, or wedged" | A script holds it, or it is paused in the app. |
| The port is busy | Another program has it open. `sessions_discover` finds Bothwire sessions; anything else you must close yourself. |
| `old_version` in `health` | A build from before the rename is still running. See [Upgrading](Upgrading.md). |

A request gets 10 seconds, or the value of `BOTHWIRE_MCP_TIMEOUT_SECS`. Waiting
with `wait_for` extends this by itself.

Contributors: how the server works and how it is tested is in
[dev/MCP-Server.md](dev/MCP-Server.md).
