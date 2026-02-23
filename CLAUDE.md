# MacTerm

A native macOS USB/Serial terminal application — the macOS equivalent of TeraTerm.

## Build & Run

```bash
# Prerequisites: Xcode 16+, xcodegen (brew install xcodegen)

# Generate the Xcode project (run after adding/removing source files)
cd /Users/user/MacTerm
xcodegen generate

# Build from command line
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build

# Or open in Xcode
open MacTerm.xcodeproj
```

The built app is at: `~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Debug/MacTerm.app`

## Testing

### Quick Smoke Test (no hardware needed)
1. Build and run the app
2. Click "New Connection" → select "Local Shell" → Connect
3. Verify the terminal renders and accepts input (type `ls`, `echo hello`)
4. Open a second Local Shell session — verify sidebar switching works
5. Right-click a session → Close — verify it's removed

### Serial Port Testing
**With real hardware** (USB-to-serial adapter, Arduino, ESP32, etc.):
1. Plug in a USB serial device
2. Click "New Connection" → Serial tab
3. Verify the device appears in the Port dropdown (e.g., `/dev/cu.usbserial-*`)
4. Select baud rate (match your device), click Connect
5. Type and verify data is sent/received

**Loopback test** (TX→RX jumper wire on a USB-to-serial adapter):
1. Connect TX pin to RX pin on the adapter
2. Open a serial connection at 115200 baud
3. Type characters — they should echo back immediately

**Without hardware** — use `socat` to create a virtual serial pair:
```bash
brew install socat
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Note the two /dev/ttys.* paths printed
# Connect MacTerm to one, use `screen` or `minicom` on the other
```

### SSH Testing
1. Click "New Connection" → SSH tab
2. Enter `localhost` / your username / port 22
3. Click Connect — verify SSH session works
4. Test with a remote host if available

## Architecture

```
MacTerm/
├── MacTermApp.swift              # @main app entry point, macro command menu
├── MacTerm.entitlements          # Sandbox disabled (needs /dev access)
├── Models/
│   ├── Session.swift             # ConnectionType enum, SessionConfig struct
│   ├── SessionStore.swift        # Observable session list management
│   ├── SerialPortManager.swift   # /dev scanner for serial devices
│   ├── SerialConnection.swift    # Direct POSIX termios serial I/O
│   ├── ConnectionProfile.swift   # Saved connection profiles + ProfileStore
│   ├── TerminalAppearance.swift  # Appearance + terminal settings (singleton)
│   ├── SSHKeyManager.swift       # SSH key scanning, generation, import
│   ├── Macro.swift               # Macro model, MacroStore, FocusedValue
│   └── XmodemTransfer.swift      # XMODEM send/receive protocol engine
└── Views/
    ├── ContentView.swift         # NavigationSplitView (sidebar + detail)
    ├── ConnectionSheet.swift     # New connection dialog (serial/SSH/shell)
    ├── SettingsView.swift        # Preferences: appearance, terminal, SSH tabs
    ├── TerminalWrapper.swift     # SwiftTerm wrapper for SSH/Shell (process-based)
    ├── SerialTerminalView.swift  # SwiftTerm wrapper for Serial (direct I/O)
    ├── SessionContainerView.swift # Serial session container with toolbar
    ├── ProcessSessionContainerView.swift # SSH/Shell container with macros
    ├── MacroEditorView.swift     # Create/edit macro sheet
    ├── MacroListView.swift       # Macro list popover with run/edit/delete
    └── XmodemProgressView.swift  # XMODEM transfer progress overlay
```

**Key design decisions:**
- Serial uses direct POSIX termios I/O (not `screen` wrapper) for raw byte access
- SSH/Shell use SwiftTerm's `LocalProcessTerminalView` which manages child processes
- Serial uses SwiftTerm's `TerminalView` + `SerialConnection` for VT100 emulation over raw serial
- Build system: `xcodegen` generates `.xcodeproj` from `project.yml`

## Dependencies

- **SwiftTerm** (SPM, from GitHub): Terminal emulation + rendering
- **macOS 14.0+**: Minimum deployment target

## Roadmap — TeraTerm Feature Parity

### Phase 1 — Core Terminal (DONE)
- [x] Multi-session management (sidebar, create, close, switch)
- [x] Serial connection with configurable baud/data bits/stop bits/parity/flow control
- [x] SSH connection via system `ssh` binary
- [x] Local shell sessions
- [x] VT100/ANSI terminal emulation (via SwiftTerm)
- [x] Direct serial I/O with POSIX termios (not screen wrapper)
- [x] DTR/RTS signal control and modem status reading

### Phase 2 — Essential Features (DONE)
- [x] Session logging to file (raw text + timestamped)
- [x] Hex display mode (view raw bytes alongside ASCII)
- [x] Send file over serial (plain text line-by-line with 50ms delay)
- [x] Send break signal (toolbar button + Cmd+B keyboard shortcut)
- [x] Connection status bar (TX/RX byte counters, CTS/DSR/DCD modem signal LEDs)
- [x] Auto-reconnect on serial port disconnect/reconnect (exponential backoff)
- [x] Find/search in terminal scrollback (SwiftTerm built-in find bar, Cmd+F)

### Phase 3 — Advanced Features (DONE)
- [x] Connection profiles (save/load named configurations)
- [x] Preferences window (font, colors, terminal size, local echo, line endings, scrollback)
- [x] XMODEM file transfer (send + receive with progress overlay)
- [x] Macro/scripting support (define, edit, run command sequences with delays)
- [x] Keyboard shortcuts for macros (Cmd+1–9 via menu bar)
- [x] SSH key management UI (scan, generate, import, delete keys; identity file selection)
- [x] SSH password authentication (works via terminal prompts in PTY)

### Phase 4 — Polish (TODO)
- [ ] YMODEM/ZMODEM file transfer
- [ ] Keyboard shortcut customization
- [ ] Menu bar integration (File → New Connection, Edit → Preferences, etc.)
- [ ] Tab-based UI option (alternative to sidebar)
- [ ] Terminal title from escape sequences
- [ ] Drag-and-drop file sending
- [ ] Export session log
- [ ] Print terminal contents
- [ ] Localization
- [ ] App icon and about window
