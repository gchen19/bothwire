# MacTerm

A native macOS USB/Serial terminal application — the macOS equivalent of [TeraTerm](https://teratermproject.github.io/).

Built with SwiftUI and [SwiftTerm](https://github.com/migueldeicaza/SwiftTerm).

![macOS](https://img.shields.io/badge/macOS-14.0%2B-blue)
![Swift](https://img.shields.io/badge/Swift-5.9-orange)

## Features

### Core Terminal
- **Serial port connections** — direct POSIX termios I/O with configurable baud rate, data bits, stop bits, parity, and flow control
- **SSH connections** — connect to remote hosts via the system `ssh` binary, with key management UI
- **Local shell sessions** — launch your default shell
- **Multi-session management** — open multiple connections simultaneously, switch via sidebar
- **VT100/ANSI terminal emulation** — full escape sequence support via SwiftTerm
- **DTR/RTS signal control** and modem status line reading (CTS, DSR, DCD)

### Data Views
- **Hex view** — split-pane hex dump with per-byte coloring and direction indicators (TX/RX)
- **Protocol decoders** — AT commands, NMEA 0183, Modbus RTU/ASCII, binary frames, JSON plugin rules
- **Decoder pane** — parallel to hex view with expandable fields, search, filter, auto-scroll
- **Session logging** — raw text, timestamped, and HTML export with color preservation

### File Transfer
- **XMODEM** — send and receive with progress overlay
- **YMODEM** — batch file transfer
- **ZMODEM** — streaming file transfer
- **Plain text** — line-by-line send with configurable delay
- **Drag-and-drop** — drop files onto the terminal to send

### Scripting & Automation
- **Python scripting bridge** — per-session Unix socket server with JSON command protocol
- **Macro system** — define, edit, and run command sequences with delays (Cmd+1-9 shortcuts)
- **CLI tool (`macterm`)** — full command-line control of serial ports and sessions (see below)

### Router/Sniffer
- **Serial-to-serial bridge** — bidirectional forwarding between two serial ports
- **Traffic log** — hex+ASCII display with direction filtering, search, and export

### Customization
- **Theme presets** — Dark, Light, Solarized Dark, Monokai, Nord
- **Custom colors** — background, text, cursor, selection
- **Font picker** — any installed monospace font, size 8-32pt
- **Connection profiles** — save and quick-launch frequent connections

## Requirements

- **macOS 14.0** (Sonoma) or later
- **Xcode 16** or later (for building from source)
- **[xcodegen](https://github.com/yonaskolb/XcodeGen)** — generates the Xcode project from `project.yml`

## Quick Start

### 1. Install prerequisites

```bash
brew install xcodegen
```

### 2. Clone and build

```bash
git clone https://github.com/yourusername/MacTerm.git
cd MacTerm
xcodegen generate
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build
```

### 3. Install to /Applications

```bash
cp -R ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Debug/MacTerm.app /Applications/
```

### 4. Install the CLI tool

```bash
./scripts/install-cli.sh
```

This builds the `macterm` binary (Release), installs it to `/usr/local/bin/`, and sets up shell completions and man page.

For user-local install without sudo:
```bash
PREFIX=~/.local ./scripts/install-cli.sh
```

## CLI Tool (`macterm`)

The `macterm` CLI provides command-line control of serial ports — either by talking to the running MacTerm GUI app or standalone in headless mode.

### App-Connected Mode

When the MacTerm GUI is running, the CLI can snoop on and interact with live sessions:

```bash
macterm sessions list              # List active sessions
macterm ports                      # List available serial ports
macterm send "AT\r"                # Send data (escape sequences interpreted: \r \n \t \0 \xNN)
macterm send --raw "literal\r\n"   # Send without escape interpretation
macterm send --hex "FF 01 03"      # Send raw hex bytes
macterm buffer                     # Read receive buffer
macterm hex dump                   # Hex dump of session data
macterm hex dump --follow           # Live stream hex data
macterm follow --rx                # Stream raw RX data
macterm decoders messages          # View decoded protocol messages
macterm config get                 # Read serial port configuration
macterm modem get                  # Read modem signals
macterm info                       # Session info
```

All commands support `--session <id>` to target a specific session and `--json` for machine-readable output.

### Headless Mode

Open a serial session without the GUI:

```bash
macterm direct /dev/cu.usbserial-1420 --baud 115200              # Interactive
macterm direct /dev/cu.usbserial-1420 --baud 115200 --background # Background (socket-only)
```

### Claude Code / AI Agent Integration

The `macterm` CLI enables AI agents (Claude Code, scripts, etc.) to interact with serial devices:

```bash
# List ports to find devices
macterm ports

# Snoop on a GUI session — send commands and read responses
macterm send "help\r"
macterm buffer

# Or open a headless session for standalone access
macterm direct /dev/cu.usbmodem201101 --baud 115200 --background
```

When a CLI client connects to a GUI session, the terminal displays a green "Remote" badge and border to indicate external access.

**Setup for Claude Code:**

1. Build and install the CLI: `./scripts/install-cli.sh` (or `PREFIX=~/.local ./scripts/install-cli.sh`)
2. Ensure `macterm` is on PATH
3. Add `Bash(macterm:*)` to allowed permissions in `.claude/settings.local.json`:
   ```json
   { "permissions": { "allow": ["Bash(macterm:*)"] } }
   ```
4. The CLI is now available to Claude Code for serial port interaction

## Usage

### Opening a connection

1. Launch MacTerm
2. Click the **+** button in the toolbar (or press **Cmd+N**)
3. Select a connection type:
   - **Serial** — pick a port from the dropdown, set baud rate. Expand "Advanced" for data bits, stop bits, parity, and flow control.
   - **SSH** — enter host, username, and port
   - **Local Shell** — opens your default shell
   - **Router** — serial-to-serial bridge (select two ports)
4. Click **Connect** (or **Save & Connect** to save as a profile)

### Toolbar actions (serial sessions)

| Button | Action |
|--------|--------|
| **Hex (#)** | Toggle hex byte view (split pane) |
| **Decoder** | Toggle protocol decoder pane |
| **Log** | Start/stop session logging |
| **Send File** | Send a text file over serial |
| **Break** | Send a break signal (also Cmd+B) |
| **Script** | Open Python script panel |
| **Macros** | Manage and run macros |

### Python Scripting

```bash
cd python && pip install -e .
```

```python
from macterm import MacTerm

mt = MacTerm()
mt.send("AT\r\n")
response = mt.wait_for("OK", timeout=5)
print(response)
```

See [docs/PythonScriptingBridge.md](docs/PythonScriptingBridge.md) for the full API reference.

## Project Structure

```
MacTerm/
├── project.yml                      # xcodegen project spec
├── CLAUDE.md                        # Development guide and roadmap
├── MacTerm/
│   ├── MacTermApp.swift             # App entry point
│   ├── Models/                      # Core data models and engines
│   │   ├── SerialConnection.swift   # Direct POSIX termios serial I/O
│   │   ├── ScriptServer.swift       # Per-session Unix socket server
│   │   ├── DecoderEngine.swift      # Protocol decoder routing
│   │   ├── RouterEngine.swift       # Serial-to-serial bridge
│   │   └── ...
│   └── Views/                       # SwiftUI views
│       ├── ContentView.swift        # Main window (sidebar + detail)
│       ├── SessionContainerView.swift # Serial session container
│       └── ...
├── MacTermCLI/                      # CLI tool source
│   ├── MacTermCLI.swift             # ArgumentParser root command
│   ├── HeadlessSession.swift        # Standalone serial session
│   └── Commands/                    # CLI subcommands
├── MacTermTests/                    # Unit tests (GUI target)
├── MacTermCLITests/                 # Unit tests (CLI target)
├── python/                          # Python scripting client package
├── scripts/                         # Install/uninstall scripts
└── docs/                            # Design documents
```

## Dependencies

| Dependency | Purpose | Source |
|------------|---------|--------|
| [SwiftTerm](https://github.com/migueldeicaza/SwiftTerm) | Terminal emulation & rendering | Swift Package Manager |
| [ArgumentParser](https://github.com/apple/swift-argument-parser) | CLI argument parsing | Swift Package Manager (CLI target only) |

Serial I/O uses POSIX `termios` APIs directly. SSH uses the system `/usr/bin/ssh` binary.

## Troubleshooting

**"No serial devices found"**
- Make sure your USB device is plugged in
- Check that the driver is installed (some USB-serial chips like CH340 need a driver on macOS)
- Try unplugging and replugging the device

**App won't open after copying to /Applications**
- Right-click the app and select **Open** (bypasses Gatekeeper on first launch)

**Build fails with "No such module 'SwiftTerm'"**
- Make sure you ran `xcodegen generate` first
- Try: `xcodebuild -resolvePackageDependencies -project MacTerm.xcodeproj`

**Serial port "Resource busy"**
- Another process has the port open. Check with: `lsof /dev/cu.yourdevice`
- Close other terminal apps (screen, minicom) that may hold the port

**CLI can't connect to GUI session**
- Ensure MacTerm GUI is running
- The per-session socket is created when a serial session is opened in the GUI

## Contributing

1. Fork the repository
2. Create a feature branch
3. After adding/removing source files, regenerate the project: `xcodegen generate`
4. Build and test:
   ```bash
   xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS'
   xcodebuild test -project MacTerm.xcodeproj -scheme MacTermCLITests -destination 'platform=macOS'
   ```
5. Submit a pull request

## License

Proprietary. All rights reserved.
