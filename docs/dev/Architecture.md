# Architecture

Three programs are built from one Rust crate, `bothwire-ui/src-tauri`:

| Program | Source | What it is |
|---|---|---|
| `bothwire-ui` | `src/main.rs`, `src/lib.rs` | The desktop app: Rust, with a React interface in a system web view (Tauri 2) |
| `bothwire` | `src/bin/bothwire.rs` | The command line |
| `bothwire-mcp` | `src/bin/bothwire_mcp.rs` | The MCP server, which speaks MCP on standard input and output |

## Who owns a port

Only one program can open a serial port. The app is that program when it is running. A
`bothwire direct` started meanwhile asks the app to open the port and becomes a window onto
that session. When the app is not running, `bothwire direct` opens the port itself, and an
app started later finds the session and can follow it or take control.

Everything else, including scripts and agents, reaches a session over a local socket. Two
kinds exist, both carrying one JSON object per line:

| Socket | Served by | For |
|---|---|---|
| `/tmp/bothwire-app.sock` | `app_control_server.rs` | The app as a whole: sessions, ports, profiles, router |
| `/tmp/bothwire-<uuid>.sock` | `script_server.rs` | One session: send, wait, hex, decoders, control lines |

On Windows these are named pipes. `ipc.rs` hides the difference, so nothing else may use
Unix sockets directly.

```
 device ── serial port ── session ──┬── terminal, hex view, decoders, log   (app)
                                    └── session socket ──┬── bothwire (CLI)
                                                         ├── Python scripts
                                                         └── bothwire-mcp ── AI agent
```

## From the port to the screen

1. A reader thread for each session reads bytes (`serial.rs`, or `pty_session.rs` for SSH
   and local shells). `stream.rs` is the interface both share.
2. The same bytes go to the session's hex store, decoders, log file and receive buffer, and
   to anyone subscribed to its socket. What the session sends goes to the hex store and
   the decoders as well (`write_and_record_tx` in `session.rs`), whoever sends it.
3. `rx_coalescer.rs` groups them, so that a fast device does not flood the interface with
   events.
4. The interface gets a `serial-rx` event with the session's id, and `useTerminals.ts`
   writes it to that session's terminal. The hex and decoder panes ask for their rows.

A file transfer is the exception. While one runs, the received bytes go to the transfer
only, what it sends is not recorded, and the port refuses what anyone else sends
(`in_transfer` in `serial.rs`). One that is cancelled or fails tells the device
first, unless the device has ended its side, and drops what the device was still sending,
before the terminal gets the line back (`transfer/line.rs`). When the port closes, the
transfer still takes what had arrived by then, and ends at once. It belongs to the port it
started on, so a reconnect does not keep it alive. `transfer::run` answers with an
`Outcome`. A send whose blocks were all accepted but whose end was not confirmed is
`Unconfirmed`, not `Failed`. The end goes to the interface with the last
`transfer-progress` event, and to the session's activity log.

A decoder keeps the two directions apart (`PerDirection` in `decoders/mod.rs`), because a
command can go out while a line is still coming in.

## The folder of a shell

The tab of a shell shows the folder it is in (`shell_folder.rs`). On macOS and Linux the
shell process is asked for it after its output has settled, so the shell needs no setup.
A shell can also send it (OSC 7), and that is the only source over SSH and on Windows.
`useTerminals.ts` reads it from the output and passes it on with `report_folder`. In a
local shell on macOS and Linux it counts only while another program, such as `ssh`, has
the terminal. When that program ends, the shell's own folder is back. Serial sessions have
no folder, whatever the device sends.

The interface gets the folder with the list of sessions (`list_sessions`,
`sessions-changed`), and only shows it: a name that the user gave stays, and no file
holds a folder. `sessionFolder.ts` makes the label.

## Rust modules

| Module (in `src-tauri/src/`) | What it does |
|---|---|
| `lib.rs` | The Tauri commands that the interface calls, and the list of open sessions |
| `session.rs`, `serial.rs`, `pty_session.rs` | A session and what it is connected to |
| `shell_folder.rs` | Which folder a shell or SSH session is in |
| `reconnect.rs` | Finds a device again after it was unplugged, by USB identity |
| `hex_store.rs`, `receive_buffer.rs`, `logger.rs` | What was received, for the hex view, for scripts and for log files |
| `decoders/` | AT, NMEA 0183, Modbus RTU and ASCII, binary frames, JSON plugins, protocol dictionaries |
| `modbus/` | The Modbus client, its transports, and the simulator |
| `transfer/` | XMODEM, YMODEM and ZMODEM |
| `router.rs` | The bridge between two ports |
| `scripts.rs`, `script_server.rs` | Running Python scripts, and the session socket |
| `client_queue.rs` | What waits to be written to a client of that socket, so that a slow one holds nothing up |
| `activity.rs` | Who connected to a session, what they changed, and how file transfers ended |
| `discovery.rs`, `external_follow.rs`, `external_control.rs` | Sessions owned by another Bothwire process |
| `settings.rs`, `profiles.rs`, `macros.rs` | Saved settings, connections and macros |
| `config_dir.rs`, `upgrade.rs` | Where files are kept, and copying them from an install under the old name |
| `bus/` | The start of SPI and I²C support, [not usable yet](../design/MultiProtocolBuses.md) |

## The interface

| Path (in `bothwire-ui/src/`) | What it does |
|---|---|
| `App.tsx` | The window: sessions, toolbar and panes |
| `components/` | One file for each pane, panel or dialog |
| `hooks/` | Behaviour shared between them, such as terminals, popovers and pane sizes |
| `settingsSync.ts` | The only way to save settings |
| `keybindings.ts`, `platform.ts` | Shortcuts, and how they differ on macOS |
| `theme.ts`, `styles.css` | Themes and all colours |
| `layout.ts` | Sizes and widths at which things move |
| `i18n/` | Text in English and Spanish |
| `featureMap.ts` | Every feature and how to reach it, [used by the tests](FeatureMap.md) |
| `devMocks.ts` | The stand-in for Rust in [browser dev mode](BrowserDevMode.md) |

The rules that are easy to break are listed in [CLAUDE.md](../../CLAUDE.md). It is written
for coding agents, but it applies to everyone.

## Elsewhere in the repository

| Path | What it is |
|---|---|
| `bothwire-ui/e2e/` | End-to-end tests, and the fake device |
| `bothwire-ui/scenarios/` | Recorded device traffic to replay |
| `python/` | The Python package for scripts |
| `bench/` | A benchmark of AI agents working on a serial device |
| `scripts/` | Installing and releasing |
| `logo/` | The logo, and the script that generates it |
