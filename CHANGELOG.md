# Changelog

What changed in each Bothwire release, for the people who install it. The
Release workflow copies a version's section into its GitHub Release, and refuses
to build a tag whose version has no section here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions
follow [Semantic Versioning](https://semver.org/); before 1.0, a minor bump
(0.x.0) may break things and a patch bump may not.

Add entries under **Unreleased** as you merge. `npm run release:bump --
<version>` in `bothwire-ui/` turns that heading into the new version.

## [Unreleased]

## [0.1.0-2] - 2026-12-25

Second pre-release. It fixes the known problems of 0.1.0-1, and it is the first version
with a bundle that installs the MCP server in Claude Desktop.

**This version has not been tested on real boards yet.** Reconnecting, two devices at
once and file transfers, also with the device unplugged halfway, were tested on Linux
with emulated USB adapters. On macOS and Windows it has not been tried with a serial
device. If you use it with your hardware, please
[say how it went](https://github.com/gchen19/bothwire/issues).

The programs in the bundle are not signed. macOS or Windows may refuse to start them, and
Claude Desktop then says only that the server failed to connect. If that happens, use the
installer.

### Added
- `bothwire-mcp.mcpb`, one file with the MCP server for macOS, Windows and Linux.
  Claude Desktop installs it with a double-click, without the app and without editing
  a configuration file (#146).
- The tab of a shell session and its row in the sessions pane show the folder it is
  in, on macOS and Linux without any setup in the shell. SSH sessions, and shells on
  Windows, show it if the shell sends it (OSC 7). A name you gave a session stays
  (#445).

### Changed
- Python scripts: a call that the session refuses, for example `send()` when the
  device is gone, now raises `BothwireError` with the reason. Most calls used to
  ignore it, so a script that relied on that now stops there (#457).
- On every system USB ports come first and ports are in numerical order, in the app,
  the CLI and the MCP server (#444).

### Fixed
- `bothwire router stop`, `pause`, `resume` and `emergency-stop` control the app's
  router instead of doing nothing, `router traffic --follow` keeps printing new
  entries, `--direction` shows one direction only, and `router status` shows the
  real state (#432).
- The values of `bothwire settings` are now used: they are the defaults for the baud
  rate, data bits, stop bits, parity, flow control and `--json` in every command
  that has those options. An option on the command line wins, and `--json=false`
  gets text for one command. `settings set` refuses values that no command can use
  (#431).
- In a session without the app, `breakpoint()` in a Python script is now an error
  instead of an endless wait, and `log()` can be read: `bothwire direct` prints it,
  and the new `bothwire follow --script-log` shows it for any session (#433).
- A file transfer ends at once when the device is unplugged or the session is
  disconnected, and says so. Before, it could go on for up to 30 seconds and then
  show an unrelated error. A received file that is already complete is saved (#443).
- A client that stops reading, such as `bothwire follow` after Ctrl+Z or in a pager,
  no longer stops its session. It misses events instead, and is told how many
  (#456).
- On Linux the list of ports leaves out built-in ports (`/dev/ttyS*`) that have no
  hardware, which were up to 32 (#444).
- Buttons, badges, coloured marks and hint texts can be read in both themes. Main
  buttons have white text in the light theme too, the switched-on "Hide log" entry
  in the script menu is no longer invisible, and lit CTS, DSR and DCD lights stand
  out on the status bar (#455).
- The details of the selected macro in the macro editor, the second line of a
  disconnected session, the question before deleting a profile and red decoder names
  can be read in both themes. The Name, Shortcut and action type fields of the macro
  editor have names for screen readers (#383).

## [0.1.0-1] - 2026-12-25

First public build, as a pre-release. Bothwire is a serial terminal for embedded
work, with a desktop app, a command-line tool and an MCP server that share one
engine.

**This version has not been tested on real boards yet.** Reconnecting, two devices
at once and file transfers were tested on Linux with emulated USB adapters. On macOS
and Windows, this version has not been tried with a serial device. If you use it with
your hardware, please [say how it went](https://github.com/gchen19/bothwire/issues).

Known problems:
- What `bothwire settings` saves is not used by any command (#431).
- `bothwire router stop`, `pause`, `resume` and `emergency-stop` do nothing. Use the
  app, or the MCP server with `BOTHWIRE_MCP_TOOLS=full`. Ctrl+C ends
  `bothwire router start` (#432).
- In a script that runs without the app, `breakpoint()` hangs and `log()` is lost (#433).
- A file transfer can take up to a minute to notice that the device was unplugged
  (#443).

### Added
- Desktop app for macOS, Windows and Linux: serial, SSH and local shell
  sessions, hex view, protocol decoders (AT, NMEA, Modbus RTU/ASCII, binary
  frames, JSON and dictionary plugins), session logging, XMODEM/YMODEM/ZMODEM
  transfer, macros, a Python scripting bridge, a serial-to-serial router and a
  Modbus client and simulator.
- A port that drops is shown in the status bar and the terminal, with the times
  it was lost and came back. Reconnect brings the session back with one press;
  Auto-reconnect does it for you, and finds the same device if it returns under
  another name.
- `bothwire`, a command-line tool that drives the app's sessions or opens a port
  on its own (`bothwire direct`).
- `bothwire sessions close <port>` closes a session by its port as well as by its
  ID, and stops a background session without the app. `sessions list` without the
  app shows the same fields as with it (#410).
- `bothwire-mcp`, an MCP server so AI agents can work with serial devices. It offers
  four tools (`serial_open`, `serial_read`, `serial_command`, `serial_close`), and all
  30 with `BOTHWIRE_MCP_TOOLS=full` (#414).
- `BOTHWIRE_CONFIG_DIR` moves the whole settings folder, for the app, `bothwire` and
  `bothwire-mcp` (#422).
- Installers: `.dmg` (macOS, Apple Silicon and Intel), NSIS and MSI (Windows),
  `.deb` and `.rpm` (Linux with glibc 2.35 or later: Ubuntu 22.04, Debian 12,
  Fedora), plus standalone CLI and MCP binaries and a `SHA256SUMS` file.
- `man bothwire`, a manual page for the command line, in the `.deb` and `.rpm` (#423).
- Install steps in every release's notes: checksum checks, and the first-launch
  steps for the unsigned macOS and Windows builds (Open Anyway, SmartScreen).
- Apache-2.0 licence. Every installer includes the licence and the notices for
  the third-party software in it; they are also attached to each release.

### Changed
- Binate is now Bothwire. The first start copies your Binate settings, profiles,
  macros, decoders and Modbus clients, and leaves the old folder as it was. The
  commands, the MCP server, the Python package and the `BOTHWIRE_*` variables
  have new names, and the old ones no longer work: see
  [Upgrading from Binate](https://github.com/gchen19/bothwire/blob/main/docs/Upgrading.md) (#368).
- Some MCP tools have new names, and the old ones no longer work. `serial_probe`,
  `serial_connect` and `direct_connect` are now `serial_open` with `serial_command`,
  `serial_receive` is `serial_read`, `session_disconnect` and `direct_disconnect` are
  `serial_close`, `app_status` is in `health` and `sessions_discover` in `sessions_list`.
  `BOTHWIRE_MCP_TOOLS` is `basic` (the default) or `full`; `core` and `min` are gone. Change
  your permission rules: see [the list](https://github.com/gchen19/bothwire/blob/main/docs/Upgrading.md#mcp-tool-names) (#414).

### Fixed
- With several sessions open, typing, Break, DTR/RTS, macros, file sends and
  logging always go to the session on screen, whatever another client opens,
  selects or closes. The CLI uses the session selected in the app instead of the
  first it finds, and the MCP tools ask which session when more than one is open
  (#357).
- Each session has its own terminal: switching shows its own output, including
  what arrived in the background and the first bytes after opening (#358).
- Settings, profiles, macros and Modbus clients survive a crash or a full disk
  during a save. One value that can't be read no longer resets the others, and a
  damaged file is kept as a copy: the app, the CLI and the MCP server say where
  (#384).
- `bothwire receive --wait-for` and `--wait-for-regex` look only at what arrived since
  the last send, so an old `OK` no longer counts as the answer to a new command.
  `--whole-buffer` also searches what came before (#408).
- `\xNN` above 7F in `bothwire send` and the MCP tools that send goes out as that
  one byte. It was sent as the two bytes of a UTF-8 character (#409).
- On Windows the list of ports keeps its order. Some ports changed places each time it
  was read (#414).
- A profile saved with RTS/CTS or XON/XOFF can be opened. The profile editor saved names
  that opening a port refuses (#424).
- `bothwire direct` ends with Ctrl+]. It said that Ctrl+C would end it, but Ctrl+C goes to
  the device, so no key did. `--reconnect` works there too, not only with `--background`
  (#430).
- The decoders of a session in the app see what you send, not only what the device
  sends: typing, macros, scripts, AI agents and Send File. Data that crosses in the two
  directions no longer ends up in one message. Send File shows in the hex view too.
  A decoder that is on also shows a password you type, as the hex view always did
  (#390).
- The decoder pane lists every message when many arrive at once, and marks what you sent
  as TX. **Clear** deletes the messages, so they don't come back, and the CLI and AI
  agents no longer see them either (#390).
- A decoder starts afresh when you turn it on, without half a line from before (#390).
- A command is listed before the device's answer in the hex view and the decoder pane. The
  hex view put a short answer first whenever both were new, and a busy computer could
  swap them in both places. A row of the hex view now ends when the other side sends
  something, so a prompt and the next answer are no longer in one row (#418).
- The NMEA decoder names the fields of GGA, RMC, GSV, GSA, VTG and GLL from any
  satellite system. It knew only GPS, and only GGA and RMC (#394).
- The hex view has one bar on each side of the text, and shows all sixteen characters.
  It drew two on the left, which pushed the last characters out of sight (#393).
- XMODEM works with devices that know only the older checksum, in both directions. The
  CRC is still used when the device supports it (#391).
- Cancelling a file transfer tells the device, so that its console works again at once.
  So does a transfer that fails on our side. What the device was still sending no longer
  fills the terminal (#392).
- Receiving with YMODEM no longer leaves the device's `sb` waiting after the file is
  complete. If the device offers more files, the app takes the first, ends the transfer
  and says that there were more (#412). A ZMODEM send no longer fails when `rz` has only
  just started (#392).
- A byte lost or damaged on the line no longer ends an XMODEM or YMODEM transfer, or
  leaves a cut-off file that counts as complete. The block is sent again. A YMODEM file
  that is shorter than the device announced is an error (#391).
- An XMODEM or YMODEM send is complete only when the device confirms the end of the file.
  If it took every block but does not confirm the end, the app says "Sent, not confirmed
  by the device" and not that the transfer failed. Some devices restart without an
  answer, and the port of some is gone by then (#391, #412).
- A cancelled or failed send shows how much was sent, not the size of the whole file. A
  received file shows its size, and a cancelled receive says that nothing was saved
  (#412).
- The activity panel shows how each file transfer ended (#412).
- A ZMODEM transfer stops at once when the device cancels it (#392).
- A ZMODEM receive starts at once when `sz` is already running on the device, where it
  waited 20 seconds, and keeps up with devices that send fast over USB (#441).
- While a file transfer runs, no other data can be sent on that session. Typing, macros,
  scripts and Send File fail at once, where they waited and could end up between the
  blocks of the file (#392).

### Removed
- The original SwiftUI macOS app and Swift CLI. Their source is only in the Git
  history now (`git log -- legacy/swift`).
