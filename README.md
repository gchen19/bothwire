# MacTerm

A native macOS USB/Serial terminal application — the macOS equivalent of [TeraTerm](https://teratermproject.github.io/).

Built with SwiftUI and [SwiftTerm](https://github.com/migueldeicaza/SwiftTerm).

![macOS](https://img.shields.io/badge/macOS-14.0%2B-blue)
![Swift](https://img.shields.io/badge/Swift-5.9-orange)
![License](https://img.shields.io/badge/license-MIT-green)

## Features

- **Serial port connections** — direct POSIX termios I/O with configurable baud rate, data bits, stop bits, parity, and flow control
- **SSH connections** — connect to remote hosts via the system `ssh` binary
- **Local shell sessions** — launch your default shell
- **Multi-session management** — open multiple connections simultaneously, switch via sidebar
- **VT100/ANSI terminal emulation** — full escape sequence support via SwiftTerm
- **Hex view** — split-pane hex dump display for inspecting raw bytes
- **Session logging** — log to file in raw or timestamped format
- **Connection profiles** — save and quick-launch frequent connections
- **Appearance settings** — theme presets (Dark, Light, Solarized, Monokai, Nord), custom colors, font picker
- **DTR/RTS signal control** and modem status line reading (CTS, DSR, DCD, RI)

## Requirements

- **macOS 14.0** (Sonoma) or later
- **Xcode 16** or later (for building from source)
- **[xcodegen](https://github.com/yonaskolb/XcodeGen)** — generates the Xcode project from `project.yml`

## Quick Start

### 1. Install prerequisites

```bash
# Install xcodegen via Homebrew
brew install xcodegen
```

Xcode must be installed from the Mac App Store or [developer.apple.com](https://developer.apple.com/xcode/). After installing, make sure the command-line tools are selected:

```bash
xcode-select --install
```

### 2. Clone the repository

```bash
git clone https://github.com/yourusername/MacTerm.git
cd MacTerm
```

### 3. Generate the Xcode project

```bash
xcodegen generate
```

This reads `project.yml` and creates `MacTerm.xcodeproj` with the SwiftTerm SPM dependency configured.

### 4. Build

**From the command line:**

```bash
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build
```

**From Xcode:**

```bash
open MacTerm.xcodeproj
```

Then press **Cmd+R** to build and run.

### 5. Install to /Applications (optional)

```bash
# Find the built app
APP_PATH=$(xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -showBuildSettings 2>/dev/null | grep " BUILT_PRODUCTS_DIR" | awk '{print $3}')

# Copy and sign
cp -R "$APP_PATH/MacTerm.app" /Applications/
codesign --force --deep --sign - /Applications/MacTerm.app
```

Or simply:

```bash
# If using the default DerivedData location
cp -R ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Debug/MacTerm.app /Applications/
codesign --force --deep --sign - /Applications/MacTerm.app
```

## Usage

### Opening a connection

1. Launch MacTerm
2. Click the **+** button in the toolbar (or press **Cmd+N**)
3. Select a connection type:
   - **Serial** — pick a port from the dropdown, set baud rate. Expand "Advanced" for data bits, stop bits, parity, and flow control.
   - **SSH** — enter host, username, and port
   - **Local Shell** — opens your default shell
4. Click **Connect** (or **Save & Connect** to save as a profile)

### Serial port testing

**With real hardware** (USB-to-serial adapter, Arduino, ESP32, etc.):

1. Plug in a USB serial device
2. Open a new Serial connection — the device should appear as `/dev/cu.usbserial-*` or similar
3. Match the baud rate to your device

**Loopback test** (short TX to RX on a USB-to-serial adapter):

1. Wire the TX pin to the RX pin
2. Connect at any baud rate
3. Type — characters should echo back immediately

**Virtual serial ports** (no hardware needed):

```bash
brew install socat
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Note the two /dev/ttys.* paths it prints
# Connect MacTerm to one, and use `screen /dev/ttys.X 115200` for the other
```

### Toolbar actions (serial sessions)

| Button | Action |
|--------|--------|
| **#** | Toggle hex byte view (split pane) |
| **Doc** | Start/stop session logging to file |
| **Send File** | Send a text file over the serial connection |
| **Break** | Send a break signal |

### Appearance settings

Open **MacTerm → Settings** (Cmd+,) to customize:

- **Theme presets** — Dark, Light, Solarized Dark, Monokai, Nord
- **Custom colors** — background, default text, cursor, selection
- **Font** — any installed monospace font, size 8–32pt

> ANSI color escape sequences from connected devices are always rendered correctly regardless of your color settings. The background/foreground settings only control the *default* colors.

### Connection profiles

- Right-click a session in the sidebar → **Save as Profile**
- Or use **Save & Connect** in the connection dialog
- Saved profiles appear in the sidebar for one-click reconnection
- Profiles persist across app restarts (stored in `~/Library/Application Support/MacTerm/profiles.json`)

## Project Structure

```
MacTerm/
├── project.yml                      # xcodegen project spec
├── CLAUDE.md                        # Development notes and roadmap
├── MacTerm/
│   ├── MacTermApp.swift             # App entry point + Settings scene
│   ├── MacTerm.entitlements         # Sandbox disabled (needs /dev access)
│   ├── Assets.xcassets/             # App icon
│   ├── Models/
│   │   ├── Session.swift            # ConnectionType enum, SessionConfig
│   │   ├── SessionStore.swift       # Observable session list
│   │   ├── SerialPortManager.swift  # /dev scanner for serial devices
│   │   ├── SerialConnection.swift   # Direct POSIX termios serial I/O
│   │   ├── SessionLogger.swift      # File logging (raw + timestamped)
│   │   ├── ConnectionProfile.swift  # Saved connection profiles (JSON)
│   │   └── TerminalAppearance.swift # Theme/color/font persistence
│   └── Views/
│       ├── ContentView.swift        # Main window (sidebar + detail)
│       ├── ConnectionSheet.swift    # New connection dialog
│       ├── TerminalWrapper.swift    # SwiftTerm for SSH/Shell sessions
│       ├── SerialTerminalView.swift # SwiftTerm for serial sessions
│       ├── SessionContainerView.swift # Serial session + hex + status bar
│       ├── HexView.swift            # Hex dump display
│       └── SettingsView.swift       # Preferences window
```

## Dependencies

| Dependency | Purpose | Source |
|------------|---------|--------|
| [SwiftTerm](https://github.com/migueldeicaza/SwiftTerm) | Terminal emulation & rendering | Swift Package Manager |

No other external dependencies. Serial I/O uses POSIX `termios` APIs directly. SSH uses the system `/usr/bin/ssh` binary.

## Troubleshooting

**"No serial devices found"**
- Make sure your USB device is plugged in
- Check that the driver is installed (some USB-serial chips like CH340 need a driver on macOS)
- Try unplugging and replugging the device

**App won't open after copying to /Applications**
- Right-click the app → **Open** (bypasses Gatekeeper on first launch)
- Or re-sign: `codesign --force --deep --sign - /Applications/MacTerm.app`

**Build fails with "No such module 'SwiftTerm'"**
- Make sure you ran `xcodegen generate` first
- Try: `xcodebuild -resolvePackageDependencies -project MacTerm.xcodeproj`

**Serial port permission denied**
- The app requires sandbox to be disabled (already configured in entitlements)
- On some systems you may need to grant Terminal/Xcode full disk access in System Settings → Privacy & Security

## Contributing

1. Fork the repository
2. Create a feature branch
3. After adding/removing source files, regenerate the project: `xcodegen generate`
4. Build and test: `xcodebuild -project MacTerm.xcodeproj -scheme MacTerm build`
5. Submit a pull request

## License

MIT
