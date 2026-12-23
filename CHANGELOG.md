# Changelog

What changed in each Bothwire release, for the people who install it. The
Release workflow copies a version's section into its GitHub Release, above
GitHub's generated list of merged pull requests, and refuses to build a tag
whose version has no section here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions
follow [Semantic Versioning](https://semver.org/); before 1.0, a minor bump
(0.x.0) may break things and a patch bump may not.

Add entries under **Unreleased** as you merge. `npm run release:bump --
<version>` in `bothwire-ui/` turns that heading into the new version.

## [Unreleased]

First public release. Bothwire is a serial terminal for embedded work, with a
desktop app, a command-line tool and an MCP server that share one engine.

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
- `bothwire-mcp`, an MCP server so AI agents can work with serial devices.
- Installers: `.dmg` (macOS, Apple Silicon and Intel), NSIS and MSI (Windows),
  `.deb` and `.rpm` (Linux with glibc 2.35 or later: Ubuntu 22.04, Debian 12,
  Fedora), plus standalone CLI and MCP binaries and a `SHA256SUMS` file.
- Install steps in every release's notes: checksum checks, and the first-launch
  steps for the unsigned macOS and Windows builds (Open Anyway, SmartScreen).
- Apache-2.0 licence. Every installer includes the licence and the notices for
  the third-party software in it; they are also attached to each release.

### Changed
- Binate is now Bothwire. The first start copies your Binate settings, profiles,
  macros, decoders and Modbus clients, and leaves the old folder as it was. The
  commands, the MCP server, the Python package and the `BOTHWIRE_*` variables
  have new names, and the old ones no longer work: see
  [Upgrading from Binate](docs/Upgrading.md) (#368).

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
- `\xNN` above 7F in `bothwire send`, `serial_send` and `serial_probe` goes out as that
  one byte. It was sent as the two bytes of a UTF-8 character (#409).

### Known limits
- XMODEM works only with CRC. A device that knows only the older checksum mode does not
  get the file.
- Cancelling a file transfer does not tell the device, which may wait for more data until
  it gives up.
- In the app, the decoders see what a device sends, not what you send to it.

### Removed
- The original SwiftUI macOS app and Swift CLI. Their source is only in the Git
  history now (`git log -- legacy/swift`).
