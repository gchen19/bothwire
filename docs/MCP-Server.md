# MCP server

`bothwire-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
server. It lets an AI agent list serial ports, open them, and send and receive
data; with every tool turned on, also read the hex view and protocol decoders and
bridge two ports. Any MCP client that can start a program over stdio can use it.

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
| Windows `-setup.exe` | `%LOCALAPPDATA%\Bothwire\bothwire-mcp.exe` |
| Windows `.msi` | `C:\Program Files\Bothwire\bothwire-mcp.exe` |

### As a bundle for Claude Desktop

Releases after 0.1.0-1 have `bothwire-mcp.mcpb`, which holds the MCP server and the
CLI it needs. You do not need the app or a configuration file: download it, open it
with Claude Desktop and confirm. If a double-click does not open it, use **Settings →
Extensions → Advanced settings → Install Extension…**. The **Tools** setting is
[`basic` or `full`](#which-tools-are-offered).

It runs on macOS (Apple silicon and Intel), and on Windows and Linux on x86_64. It is
not code-signed yet, so macOS or Windows may refuse to start the server, and the client
then says only that it failed to connect. If that happens, use the installer.

## Connect a client

The examples use `/usr/local/bin/bothwire-mcp`. Replace it with your path from the
table above, written out in full.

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
one of them at the right baud rate. It should call `serial_open` twice, without
and with a port, and then `serial_read`.

## Which tools are offered

There are two tiers. `basic` is four tools, which is all it takes to talk to a
device. `full` is all 30. A longer list costs the agent context, and most work
does not need it.

| Value | Tools |
|---|---|
| `basic` (default) | `serial_open`, `serial_read`, `serial_command`, `serial_close` |
| `full` | those, and sending without waiting, modem lines and break, the hex view, protocol decoders, session lists, a health check, live data and the router |

To get all of them, set `BOTHWIRE_MCP_TOOLS` and restart the client:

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

In `basic`, the agent is told what `full` adds, so it can suggest the change.
Any other value prints a warning and gives you `basic`. That includes `core` and
`min` from builds before 0.1.0; [Upgrading](Upgrading.md#mcp-tool-names) lists
the tool names that changed with them.

### Loading the tools up front

Claude Code shows an agent only the names of MCP tools and loads the rest when
the agent asks for it. That is right for most projects, and the server does not
ask for anything else. In a firmware project, where nearly every session needs
the device, you can have the tools loaded from the start. Put this in the
project's own `.mcp.json`, so that your other projects do not pay for it:

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp",
      "alwaysLoad": true
    }
  }
}
```

### Allowing tools without being asked

A client names the tools `mcp__bothwire__<tool>`. In Claude Code, the permission
rule `mcp__bothwire__serial_read` lets the agent read without asking, and
`mcp__bothwire` allows every tool. Read [Safety](#safety) first.

## Tools

Every tool returns JSON. A failure is `{"ok": false, "error": "..."}` and the
result is marked `isError`, so a client can tell without reading the text.

`session_id` can be left out only when exactly one session is open. With several,
the call fails and lists them; the server never picks one for you.

### Basic

| Tool | What it does |
|---|---|
| `serial_open` | Opens `port` and keeps it open, so that nothing the device prints is lost between calls. Without `port`, lists the ports of this computer. Settings: `baud` (default 115200), `data_bits` (8), `parity` (`none`, `even`, `odd`) and `stop_bits` (1). What `bothwire settings` stores does not count here. If the port is open already, returns that session, with `already_open: true`; if you ask for another baud rate, data bits, parity or stop bits, a background session of this server is changed to them. On any other session, such as one in the app, the call fails and changes nothing. |
| `serial_read` | Returns what arrived since your last read or command, or since `cursor`. Sends nothing. With `wait_for` it first waits for that text, up to `timeout_sec` (default 5, at most 120). With `listen_sec` it first listens for that long, whatever arrives. `connected: false` means that the device is gone. |
| `serial_command` | Sends `command` and returns only the reply. Ends the command with `\r`, or with `ending`. The reply is over when `expect` appears, or else when the device has been quiet for 0.4 s, so pass `expect` for a command that takes time; `timeout_sec` (default 5, at most 120) is the longest wait. |
| `serial_close` | Closes a session and frees its port. Needs `session_id`. |

- `serial_open` uses the app if it is running (`mode: "app"`), otherwise a
  background session (`mode: "headless"`). A background session opens the port
  again if the device comes back within 30 seconds; otherwise it ends, and what it
  had captured is gone. `reconnect: false`, when the session is opened, makes it end
  at once. In the app, its own setting decides.
- **A session stays open until it is closed**, also after the agent has finished. If
  an agent left one behind, `bothwire sessions list` shows it and
  `bothwire sessions close <port>` ends it.
- A Python script can use a background session too. `bothwire follow --script-log` shows
  what it logs; `breakpoint()` is an error there, because it needs the app.
- `wait_for` matches only data that came after the last send (yours, or anyone's in
  that session) and that no read or command of yours has returned, or data after
  `cursor`. So waiting for a prompt does not find the previous one.
- What came before a command, or before the last send that `wait_for` starts at, is
  not part of the answer. If you have not read it yet, `unread_before` says how many
  bytes it is, and `note` which `cursor` to pass to `serial_read` for it.
- An argument that a basic tool does not have is an error that lists the valid ones.
- In `command` and `ending`, `\r`, `\n`, `\t`, `\0` and `\\` work as usual, `\xNN` is
  that one byte, and anything else is UTF-8.
- `serial_close` closes a session in the app, or a background one, including one
  that an earlier run of the server, or you in a terminal, started. It does not
  close a session of another program's window.

A port is always opened without flow control. For that, open it in the app or with
`bothwire direct`, and the tools can then use that session. There are no MCP tools
for file transfer or for the Modbus client. While the app transfers a file on a
session, sends to that session fail.

The tools below need `full`.

### Ports and sending

| Tool | What it does |
|---|---|
| `ports_list` | Lists the serial ports, as `serial_open` without a port does: USB ports first, in numerical order. On Linux, built-in ports (`/dev/ttyS*`) without hardware are left out. You can still give the path of one, but Linux may refuse to open it. |
| `serial_send` | Sends text, or hex bytes with `hex: true`, and does not wait. The text takes the same escapes as `serial_command`. Returns `cursor`, the position where the reply starts. |

### Sessions and modem lines

| Tool | What it does |
|---|---|
| `sessions_list` | Lists every session on this computer, the app's and background ones, after checking that each still answers. Removes what dead ones left behind. |
| `session_info` | Port, baud rate, byte counters and connection state of one session. |
| `session_select` | Makes a session the default for the `bothwire` CLI. |
| `modem_status` | Reads DTR, RTS, CTS, DSR, DCD and RI. |
| `modem_set` | Sets or clears `dtr` or `rts`. On many boards this resets the chip. |
| `send_break` | Sends a break signal. |
| `health` | A quick check: whether the app runs and its version, every session, and the CLI. Start here when something fails. |

### Hex and decoders

| Tool | What it does |
|---|---|
| `hex_dump` | Sent and received bytes since your last `hex_dump`, or since `cursor`. |
| `hex_clear` | Empties the hex view. |
| `decoder_list` | Lists the decoders and which are on. |
| `decoder_enable`, `decoder_disable` | Turns one on or off for a session. Argument: `decoder_id`. |
| `decoder_messages` | The newest decoded messages, `limit` of them. |

### Live data

These collect events for a limited time and then return: `duration_ms` (default
2000, at most 30000) or `max_events` (default 200, at most 1000), whichever comes
first. Call again to keep watching.

| Tool | What it does |
|---|---|
| `follow_hex` | Hex view events of a session. |
| `follow_decoder` | Decoded messages of a session. |
| `follow_traffic` | Data crossing the router. |

An event `dropped` in the answer of `follow_hex` or `follow_decoder` says that `count`
events are missing there, because they came faster than they were read.

### Router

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
| `serial_read`, `serial_command` | `max_bytes`: 4096, up to 16384 | Call `serial_read` again, or pass `next_cursor` as `cursor` |
| `hex_dump` | `max_bytes`: 2048, up to 16384 | Call again, or pass `next_cursor` as `cursor` |
| `decoder_messages` | `limit`: 200, up to 1000 | Raise `limit` |
| `router_traffic` | `limit`: 200, up to 1000 | Pass `next_index` as `since` |

- A `cursor` counts every byte the session has received since it opened.
  `end_cursor` is where the data ends now; pass it to skip what is waiting.
  `hex_dump` has its own cursors, which count rows.
- The server remembers your last read for each session until it is restarted.
  Reading removes nothing.
- `data_hex` is the exact bytes. It is there when they are not valid text.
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
| "Bothwire isn't running" | That tool needs the app. Start it; for a port, `serial_open` works without it. |
| The agent says a tool is missing | It has the `basic` tools. See [Which tools are offered](#which-tools-are-offered). |
| The app "looks wedged" | The app accepted the connection and did not answer. Restart it. |
| A session is "busy, paused, or wedged" | A script holds it, or it is paused in the app. |
| The port is busy | Another program has it open. `bothwire sessions list` in a terminal, or the tool `sessions_list`, finds Bothwire sessions; anything else you must close yourself. |
| `old_version` in `health` | A build from before the rename is still running. See [Upgrading](Upgrading.md). |

A request gets 10 seconds, or the value of `BOTHWIRE_MCP_TIMEOUT_SECS`. Waiting
with `wait_for` extends this by itself.

Contributors: how the server works and how it is tested is in
[dev/MCP-Server.md](dev/MCP-Server.md).
