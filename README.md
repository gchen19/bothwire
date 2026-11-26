# Binate

A USB/Serial terminal — a TeraTerm-style tool for talking to embedded devices over serial. Cross-platform: **macOS, Linux, and Windows**.

The primary, actively-developed product is the **Tauri app** in [`binate-ui/`](binate-ui/) (Rust backend + React/TypeScript frontend). A legacy SwiftUI macOS app and the `binate` CLI also live in this repo — the SwiftUI app is in maintenance only ([details](CLAUDE.md)).

![macOS](https://img.shields.io/badge/macOS-supported-blue)
![Linux](https://img.shields.io/badge/Linux-supported-orange)
![Windows](https://img.shields.io/badge/Windows-supported-blue)
![Tauri](https://img.shields.io/badge/Tauri-2.x-24c8db)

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
- **CLI tool (`binate`)** — full command-line control of serial ports and sessions (see below)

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
git clone https://github.com/yourusername/Binate.git
cd Binate
xcodegen generate
xcodebuild -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS' build
```

### 3. Install to /Applications

```bash
cp -R ~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/Binate.app /Applications/
```

### 4. Install the CLI tool

```bash
./scripts/install-cli.sh
```

This builds the `binate` binary (Release), installs it to `/usr/local/bin/`, and sets up shell completions and man page.

For user-local install without sudo:
```bash
PREFIX=~/.local ./scripts/install-cli.sh
```

## CLI Tool (`binate`)

The `binate` CLI provides command-line control of serial ports — either by talking to the running Binate GUI app or standalone in headless mode.

### App-Connected Mode

When the Binate GUI is running, the CLI can snoop on and interact with live sessions:

```bash
binate sessions list              # List active sessions
binate ports                      # List available serial ports
binate send "AT\r"                # Send data (escape sequences interpreted: \r \n \t \0 \xNN)
binate send --raw "literal\r\n"   # Send without escape interpretation
binate send --hex "FF 01 03"      # Send raw hex bytes
binate buffer                     # Read receive buffer
binate hex dump                   # Hex dump of session data
binate hex dump --follow           # Live stream hex data
binate follow --rx                # Stream raw RX data
binate decoders messages          # View decoded protocol messages
binate config get                 # Read serial port configuration
binate modem get                  # Read modem signals
binate info                       # Session info
```

All commands support `--session <id>` to target a specific session and `--json` for machine-readable output.

### Headless Mode

Open a serial session from the command line:

```bash
binate direct /dev/cu.usbserial-1420 --baud 115200              # Interactive
binate direct /dev/cu.usbserial-1420 --baud 115200 --background # Background (socket-only)
```

If the Binate app is running, the session is created **inside the app** and this command proxies
stdio to it — so it shows up in the sidebar like any other session, and the app owns the port.
With no app running, the port is opened in this process. `--standalone` forces the second
behaviour; `--keep` leaves a delegated session open in the app after the command exits.

### Claude Code / AI Agent Integration

The `binate` CLI enables AI agents (Claude Code, scripts, etc.) to interact with serial devices:

```bash
# List ports to find devices
binate ports

# Snoop on a GUI session — send commands and read responses
binate send "help\r"
binate buffer

# Or open a headless session for standalone access
binate direct /dev/cu.usbmodem201101 --baud 115200 --background
```

When a CLI client connects to a GUI session, the terminal displays a green "Remote" badge and border to indicate external access.

**Setup for Claude Code:**

1. Build and install the CLI: `./scripts/install-cli.sh` (or `PREFIX=~/.local ./scripts/install-cli.sh`)
2. Ensure `binate` is on PATH
3. Add `Bash(binate:*)` to allowed permissions in `.claude/settings.local.json`:
   ```json
   { "permissions": { "allow": ["Bash(binate:*)"] } }
   ```
4. The CLI is now available to Claude Code for serial port interaction

## Usage

### Opening a connection

1. Launch Binate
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
from binate import Binate

mt = Binate()
mt.send("AT\r\n")
response = mt.wait_for("OK", timeout=5)
print(response)
```

See [docs/PythonScriptingBridge.md](docs/PythonScriptingBridge.md) for the full API reference.

## Project Structure

```
Binate/
├── project.yml                      # xcodegen project spec
├── CLAUDE.md                        # Development guide and roadmap
├── Binate/
│   ├── BinateApp.swift             # App entry point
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
├── BinateCLI/                      # CLI tool source
│   ├── BinateCLI.swift             # ArgumentParser root command
│   ├── HeadlessSession.swift        # Standalone serial session
│   └── Commands/                    # CLI subcommands
├── BinateTests/                    # Unit tests (GUI target)
├── BinateCLITests/                 # Unit tests (CLI target)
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
- Try: `xcodebuild -resolvePackageDependencies -project Binate.xcodeproj`

**Serial port "Resource busy"**
- Another process has the port open. Check with: `lsof /dev/cu.yourdevice`
- Close other terminal apps (screen, minicom) that may hold the port

**CLI can't connect to GUI session**
- Ensure Binate GUI is running
- The per-session socket is created when a serial session is opened in the GUI

## Contributing

1. Fork the repository
2. Create a feature branch
3. After adding/removing source files, regenerate the project: `xcodegen generate`
4. Build and test:
   ```bash
   xcodebuild test -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS'
   xcodebuild test -project Binate.xcodeproj -scheme BinateCLITests -destination 'platform=macOS'
   ```
5. Submit a pull request

## Continuous Integration & Deployment

CI/CD runs on a **self-hosted GitHub Actions runner** — the default push/PR path uses no GitHub-hosted minutes. Two workflows live in `.github/workflows/`.

### CI — `build.yml`

Runs on every push and pull request to `main`. A `concurrency` group cancels a superseded run so they don't stack on the self-hosted runners.

| Job | Runs on | What it does |
|-----|---------|--------------|
| **Tauri (Rust + TypeScript)** | `[self-hosted, binate]` | `cargo clippy -D warnings`, `cargo fmt --check`, dependency audit (gates on prod npm deps + cargo vulnerabilities), `cargo test`, `vitest`, `tauri build` |
| **Tauri (Windows)** | `[self-hosted, windows, binate-win]` | `npm install`, `cargo clippy -D warnings`, `cargo test`, `tauri build --debug --no-bundle`. Its specific value is compiling + testing the Windows-only named-pipe IPC backend (`src/ipc.rs`), which no other job builds. vitest is intentionally skipped (the slow runner can't boot a worker inside vitest's hardcoded 60s budget; the TS tests are platform-agnostic and covered by the Linux job). See [docs/WindowsBuildSetup.md](docs/WindowsBuildSetup.md) |
| **E2E (Windows)** | `[self-hosted, windows, binate-win]` | Drives the real app via `tauri-driver` + `msedgedriver` + WebView2; runs the `smoke.e2e.ts` spec (the other specs need the pty-backed virtual-serial harness, which is POSIX-only). Catches Windows-specific runtime regressions — WebView2 init, named-pipe IPC at runtime, the React app actually mounting — that compile + unit tests can't |
| **Linux Swift CLI** | `[self-hosted, binate]` | `swift build` + `swift test` |
| **E2E (WebdriverIO)** | `[self-hosted, binate]` | Drives the real app via `tauri-driver` + `WebKitWebDriver` under `Xvfb`. The harness (`binate-ui/scripts/e2e.sh` + `e2e/virtual-serial.py`) creates per-spec virtual serial ports so the script-panel specs can open a session headlessly |
| **macOS CLI Build / Tests** | `[self-hosted, binate-mac]` | `xcodegen generate`, then `xcodebuild build` + `xcodebuild test` for the **`BinateCLI`** target only. Runs on the self-hosted Apple Silicon runner on every push/PR. The SwiftUI `Binate` app is excluded — it's being sunset for the Tauri UI, and its app-hosted `BinateTests` would launch a window on the runner |

Clippy, rustfmt, the dependency audit, unit tests, and the E2E suite are all gating. (The audit gates on *production* npm deps and cargo *vulnerabilities*; dev-only test-runner advisories and Tauri's upstream "unmaintained" GTK3 warnings are reported but not gated, as they're not actionable.)

### CD — `release.yml`

Triggered by pushing a `v*` tag (or *Run workflow* with a tag). Builds artifacts across all three self-hosted runners (Linux, macOS, Windows) and publishes a GitHub Release with an attached `SHA256SUMS`:

| Platform | Artifacts |
|----------|-----------|
| Linux | `Binate_<version>_amd64.deb` (Tauri `.deb` bundle) · `binate-ui-linux-x86_64` (Tauri app binary) · `binate-linux-x86_64` (`binate` CLI) · `binate-mcp-linux-x86_64` (MCP server) |
| macOS | `binate-macos-aarch64` (`binate` CLI) · `binate-mcp-macos-aarch64` (MCP server) — no app bundle yet (gh #138) |
| Windows | `Binate_<version>_x64-setup.exe` (NSIS installer) · `Binate_<version>_x64_en-US.msi` (MSI installer) · `binate-ui-windows-x86_64.exe` (portable Tauri app) · `binate-windows-x86_64.exe` (`binate` CLI) · `binate-mcp-windows-x86_64.exe` (MCP server) |

Standalone binaries are named `<name>-<os>-<arch>[.exe]` (gh #142). The arch is taken from the Rust host triple of the runner that built them, so the names above are what today's runners produce rather than constants in the workflow. `binate` here is the **Rust** CLI — the one `binate-mcp` shells out to; the legacy Swift CLI is no longer a release asset. Nothing is code-signed yet (gh #139, gh #140). How to install a downloaded binary and point an MCP client at it: [docs/Install.md](docs/Install.md#prebuilt-downloads).

```bash
git tag v0.1.0
git push origin v0.1.0   # → builds artifacts and publishes the release
```

### Setting up a self-hosted runner

Runners are registered per-repo, one directory each. There are three: a **Linux** runner labelled `binate` (Tauri / Linux Swift / E2E), a **macOS** runner labelled `binate-mac` (the Swift app + CLI build/test), and a **Windows** runner labelled `binate-win` (the Tauri Windows build/test).

**Linux runner** (`binate`):

```bash
# 1. Download + extract the runner into a per-repo directory
mkdir ~/actions-runner-binate && cd ~/actions-runner-binate
curl -O -L https://github.com/actions/runner/releases/download/v2.334.0/actions-runner-linux-x64-2.334.0.tar.gz
tar xzf actions-runner-linux-x64-2.334.0.tar.gz

# 2. Register against the repo with the `binate` label. Get a token from
#    Settings → Actions → Runners → New self-hosted runner, or via gh:
#    gh api -X POST repos/<owner>/Binate/actions/runners/registration-token --jq .token
./config.sh --url https://github.com/<owner>/Binate --token <TOKEN> --labels binate --unattended

# 3. Install + start as a service (survives reboot)
sudo ./svc.sh install
sudo ./svc.sh start
```

**macOS runner** (`binate-mac`) — register on the Mac in its own directory so it
doesn't collide with any other repo's runner. The package is `osx-arm64` on Apple
Silicon (`osx-x64` on Intel), and `svc.sh` installs a per-user LaunchAgent, so **no
`sudo`** is needed:

```bash
# 1. Download + extract the macOS (Apple Silicon) runner
mkdir ~/actions-runner-binate && cd ~/actions-runner-binate
curl -O -L https://github.com/actions/runner/releases/download/v2.334.0/actions-runner-osx-arm64-2.334.0.tar.gz
tar xzf actions-runner-osx-arm64-2.334.0.tar.gz

# 2. Register with the `binate-mac` label
TOKEN=$(gh api -X POST repos/<owner>/Binate/actions/runners/registration-token --jq .token)
./config.sh --url https://github.com/<owner>/Binate --token "$TOKEN" \
  --name "$(hostname -s)-binate-mac" --labels binate-mac --unattended --replace

# 3. Install + start as a LaunchAgent (survives reboot; no sudo)
./svc.sh install
./svc.sh start
```

**Windows runner** (`binate-win`) — full step-by-step procedure for a fresh
box is in [docs/WindowsRunnerSetup.md](docs/WindowsRunnerSetup.md). Summary:
register on the Windows box in its own directory; install the build toolchain
(MSVC C++ Build Tools, Rust `stable-x86_64-pc-windows-msvc` via rustup,
Node 22 — see [docs/WindowsBuildSetup.md](docs/WindowsBuildSetup.md)); for
the E2E job additionally install **`tauri-driver`**
(`cargo install tauri-driver`) and a **`msedgedriver`** matching the box's
Edge version (download `edgedriver_win64.zip` from
`msedgedriver.microsoft.com/<version>/` and extract to
`C:\Users\<user>\tools\msedgedriver\`).

> **Why interactive, not a service.** The `E2E (Windows)` job drives the real
> `.exe` via `tauri-driver` + `msedgedriver` + WebView2. WebView2 needs a
> desktop context to initialize — services in Windows session 0 don't have
> one, and msedgedriver returns *"session not created: DevToolsActivePort
> file doesn't exist"*. The standard fix on Windows + GUI CI is to run the
> runner as a regular console process in a logged-in user session.

Register the runner once, then switch it to interactive + harden the box:

```powershell
# 1. Download + extract the Windows (x64) runner in an elevated PowerShell
mkdir C:\actions-runner; cd C:\actions-runner
Invoke-WebRequest -Uri https://github.com/actions/runner/releases/download/v2.334.0/actions-runner-win-x64-2.334.0.zip -OutFile runner.zip
Expand-Archive -Path runner.zip -DestinationPath .

# 2. Register against the repo with the binate-win label. Token via:
#    Settings -> Actions -> Runners -> New self-hosted runner, or
#    gh api -X POST repos/<owner>/Binate/actions/runners/registration-token --jq .token
.\config.cmd --url https://github.com/<owner>/Binate --token <TOKEN> `
  --name windows-runner-2 --labels windows,binate-win --replace --unattended

# 3. Configure interactive mode (sets up AutoLogon + a Startup-folder shortcut
#    to run.cmd). Prompts once for your Windows password. After it finishes,
#    open a *regular* (non-elevated) PowerShell and run C:\actions-runner\run.cmd
#    to start the runner immediately — or reboot and AutoLogon launches it.
& <repo>\scripts\set-runner-interactive.ps1

# 4. Harden the box for unattended use: disables hibernate, USB selective
#    suspend, network-adapter power management, and replaces the Startup
#    shortcut with a restart-loop wrapper so the runner auto-recovers if
#    run.cmd ever exits (interactive runners don't get the SCM's failure-
#    recovery actions that the service mode provided).
& <repo>\scripts\harden-runner.ps1
```

> The Windows CI job sets `CARGO_HOME`/`RUSTUP_HOME` explicitly and adds
> cargo/gh/msedgedriver to `PATH` itself rather than relying on the runner
> user's interactive profile being loaded — see the YAML comments on the
> `windows` and `windows-e2e` jobs for the per-step rationale.

The macOS jobs target `runs-on: [self-hosted, binate-mac]`, the Windows job
targets `runs-on: [self-hosted, windows, binate-win]`, and the Linux jobs target
`runs-on: [self-hosted, binate]`. The labels are kept distinct so a job only
ever lands on the OS it's built for.

**Linux runner prerequisites** — the workflows assume these are pre-installed on the box (the `apt` install step is skipped on self-hosted runners):

- **Rust** (stable) + `cargo install cargo-audit`
- **Node 22** (the workflow also pins it via `setup-node`)
- **Swift 6.0.3**
- **GTK/WebKit dev libraries:** `libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libpango1.0-dev libudev-dev`
- **E2E tools:** `cargo install tauri-driver`, `sudo apt install webkit2gtk-driver xvfb`

**macOS runner prerequisites** — pre-installed on the Mac (the Xcode-select + `brew install xcodegen` steps are skipped on self-hosted, where the runner uses its default `xcode-select` toolchain):

- **Xcode 16+** (with command-line tools)
- **xcodegen** (`brew install xcodegen`)
- **Metal Toolchain** — on Xcode 26+ the Metal compiler is no longer bundled and must be installed once with `xcodebuild -downloadComponent MetalToolchain`. SwiftTerm compiles a `.metal` shader, so the build fails without it (`cannot execute tool 'metal' due to missing Metal Toolchain`).

> **Note:** a GitHub account-level billing block (failed payment or spending limit) pauses **all** Actions dispatch — even to free self-hosted runners.

## License

Proprietary. All rights reserved.
