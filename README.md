<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="logo/bothwire-icon-light.svg">
    <img src="logo/bothwire-icon.svg" width="96" alt="Bothwire logo">
  </picture>
</p>

# Bothwire

*Bothwire* is both wires, TX and RX, and both users of a port, a person and an agent.

A USB/Serial terminal — a TeraTerm-style tool for talking to embedded devices over serial. Cross-platform: **macOS, Linux, and Windows**.

The primary, actively-developed product is the **Tauri app** in [`bothwire-ui/`](bothwire-ui/) (Rust backend + React/TypeScript frontend). The `bothwire` CLI and `bothwire-mcp` server are Rust binaries built from the same crate. The original SwiftUI macOS app (MacTerm) and its Swift CLI are retired and frozen under [`legacy/swift/`](legacy/swift/) — nothing there is built, tested or released any more.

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
- **VT100/ANSI terminal emulation** — full escape sequence support via xterm.js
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
- **CLI tool (`bothwire`)** — full command-line control of serial ports and sessions (see below)

### Router/Sniffer
- **Serial-to-serial bridge** — bidirectional forwarding between two serial ports
- **Traffic log** — hex+ASCII display with direction filtering, search, and export

### Customization
- **Theme presets** — Dark, Light, Solarized Dark, Monokai, Nord
- **Custom colors** — background, text, cursor, selection
- **Font picker** — any installed monospace font, size 8-32pt
- **Connection profiles** — save and quick-launch frequent connections

## Requirements

- **macOS** 12.3 or later, **Linux** (x86_64; Debian/Ubuntu tested) or **Windows 10/11** (x64)
- To build from source: **Rust** (stable), **Node.js 22**, and the platform's WebView build deps — see [docs/Install.md](docs/Install.md#1-prerequisites)

## Quick Start

Prebuilt installers and standalone binaries come from the GitHub Releases page — see [docs/Install.md](docs/Install.md#prebuilt-downloads). To build from source:

```bash
cd bothwire-ui
npm install
npx tauri build                                                          # the app, bundled for this OS
cd src-tauri && cargo build --release --bin bothwire --bin bothwire-mcp  # CLI + MCP server
```

Then install the CLI (binary, completions, man page) and the MCP server:

```bash
./scripts/install-cli.sh                 # or: ./scripts/install-cli.sh --prefix ~/.local
./scripts/install-mcp.sh
```

Full guide, per-platform outputs and uninstall: [docs/Install.md](docs/Install.md). Used it under its old name? See [Upgrading from Binate](docs/Upgrading.md).

## CLI Tool (`bothwire`)

The `bothwire` CLI provides command-line control of serial ports — either by talking to the running Bothwire GUI app or standalone in headless mode.

### App-Connected Mode

When the Bothwire GUI is running, the CLI can snoop on and interact with live sessions:

```bash
bothwire sessions list             # List active sessions
bothwire ports                     # List available serial ports
bothwire send "AT\r"               # Send data (escape sequences interpreted: \r \n \t \0 \xNN)
bothwire send --raw "literal\r\n"  # Send without escape interpretation
bothwire send --hex "FF 01 03"     # Send raw hex bytes
bothwire buffer                    # Read receive buffer
bothwire hex dump                  # Hex dump of session data
bothwire hex dump --follow         # Live stream hex data
bothwire follow --rx               # Stream raw RX data
bothwire decoders messages         # View decoded protocol messages
bothwire config get                # Read serial port configuration
bothwire modem get                 # Read modem signals
bothwire info                      # Session info
```

All commands support `--session <id>` to target a specific session and `--json` for machine-readable output.

### Headless Mode

Open a serial session from the command line:

```bash
bothwire direct /dev/cu.usbserial-1420 --baud 115200               # Interactive
bothwire direct /dev/cu.usbserial-1420 --baud 115200 --background  # Background (socket-only)
```

If the Bothwire app is running, the session is created **inside the app** and this command proxies
stdio to it — so it shows up in the sidebar like any other session, and the app owns the port.
With no app running, the port is opened in this process. `--standalone` forces the second
behaviour; `--keep` leaves a delegated session open in the app after the command exits.

### Claude Code / AI Agent Integration

The `bothwire` CLI enables AI agents (Claude Code, scripts, etc.) to interact with serial devices:

```bash
# List ports to find devices
bothwire ports

# Snoop on a GUI session — send commands and read responses
bothwire send "help\r"
bothwire buffer

# Or open a headless session for standalone access
bothwire direct /dev/cu.usbmodem201101 --baud 115200 --background
```

When a CLI client connects to a GUI session, the terminal displays a green "Remote" badge and border to indicate external access.

**Setup for Claude Code:**

1. Build and install the CLI: `./scripts/install-cli.sh` (or `PREFIX=~/.local ./scripts/install-cli.sh`)
2. Ensure `bothwire` is on PATH
3. Add `Bash(bothwire:*)` to allowed permissions in `.claude/settings.local.json`:
   ```json
   { "permissions": { "allow": ["Bash(bothwire:*)"] } }
   ```
4. The CLI is now available to Claude Code for serial port interaction

## Usage

### Opening a connection

1. Launch Bothwire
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
from bothwire import Bothwire

mt = Bothwire()
mt.send("AT\r\n")
response = mt.wait_for("OK", timeout=5)
print(response)
```

See [docs/PythonScriptingBridge.md](docs/PythonScriptingBridge.md) for the full API reference.

## Project Structure

```
Bothwire/
├── bothwire-ui/                     # The product: Tauri 2 app (React/TS frontend)
│   ├── src/                         #   frontend
│   └── src-tauri/                   #   Rust backend + the `bothwire` CLI and `bothwire-mcp` bins
├── python/                          # Python scripting client package
├── scripts/                         # Install / release helper scripts
├── logo/                            # The logo, and the script that generates it and the app icons
├── docs/                            # Guides and design documents
└── legacy/swift/                    # Retired SwiftUI app + Swift CLI (frozen, not built)
```

## Troubleshooting

**"No serial devices found"**
- Make sure your USB device is plugged in
- Check that the driver is installed (some USB-serial chips like CH340 need a driver on macOS)
- Try unplugging and replugging the device

**macOS says the app "can't be opened" / is from an unidentified developer**
- Release builds are not notarized yet (gh #139). Open **System Settings → Privacy & Security** and click **Open Anyway** after the first blocked launch. All the first-launch steps, Windows SmartScreen included: [docs/InstallingARelease.md](docs/InstallingARelease.md)

**Serial port "Resource busy"**
- Another process has the port open. Check with: `lsof /dev/cu.yourdevice`
- Close other terminal apps (screen, minicom) that may hold the port

**CLI can't connect to GUI session**
- Ensure Bothwire GUI is running
- The per-session socket is created when a serial session is opened in the GUI

## Contributing

1. Open (or find) an issue, then branch as `<type>/<issue>-<slug>`
2. Build and test from `bothwire-ui/`: `npm run lint`, `npm run typecheck`, `npm test`, and `cargo test` in `src-tauri/`
3. Submit a pull request

## Continuous Integration & Deployment

CI/CD runs on a **self-hosted GitHub Actions runner** — the default push/PR path uses no GitHub-hosted minutes. Two workflows live in `.github/workflows/`.

### CI — `build.yml`

Runs on every push and pull request to `main`. A `concurrency` group cancels a superseded run so they don't stack on the self-hosted runners.

| Job | Runs on | What it does |
|-----|---------|--------------|
| **Tauri (Rust + TypeScript)** | `[self-hosted, binate]` | `cargo clippy -D warnings`, `cargo fmt --check`, dependency audit (gates on prod npm deps + cargo vulnerabilities), `cargo test`, `vitest`, `tauri build` |
| **Tauri (Windows)** | `[self-hosted, windows, binate-win]` | `npm install`, `cargo clippy -D warnings`, `cargo test`, `tauri build --debug --no-bundle`. Its specific value is compiling + testing the Windows-only named-pipe IPC backend (`src/ipc.rs`), which no other job builds. vitest is intentionally skipped (the slow runner can't boot a worker inside vitest's hardcoded 60s budget; the TS tests are platform-agnostic and covered by the Linux job). See [docs/WindowsBuildSetup.md](docs/WindowsBuildSetup.md) |
| **E2E (Windows)** | `[self-hosted, windows, binate-win]` | Drives the real app via `tauri-driver` + `msedgedriver` + WebView2; runs the `smoke.e2e.ts` spec (the other specs need the pty-backed virtual-serial harness, which is POSIX-only). Catches Windows-specific runtime regressions — WebView2 init, named-pipe IPC at runtime, the React app actually mounting — that compile + unit tests can't |
| **E2E (WebdriverIO)** | `[self-hosted, binate]` | Drives the real app via `tauri-driver` + `WebKitWebDriver` under `Xvfb`. The harness (`bothwire-ui/scripts/e2e.sh` + `e2e/virtual-serial.py`) creates per-spec virtual serial ports so the script-panel specs can open a session headlessly |
| **macOS Rust CLI + MCP** | `[self-hosted, binate-mac]` | `cargo build` + `cargo test` for the `bothwire` and `bothwire-mcp` bins, including the MCP stdio handshake test. The only macOS coverage on push/PR; it replaced the Swift jobs when the Swift code was frozen under `legacy/swift/` (gh #307) |

Clippy, rustfmt, the dependency audit, unit tests, and the E2E suite are all gating. (The audit gates on *production* npm deps and cargo *vulnerabilities*; dev-only test-runner advisories and Tauri's upstream "unmaintained" GTK3 warnings are reported but not gated, as they're not actionable.)

### CD — `release.yml`

Triggered by pushing a `v*` tag (or *Run workflow* with a tag). Builds Linux, macOS and Windows on GitHub-hosted runners into a **draft** GitHub Release with an attached `SHA256SUMS`, which a person publishes after QA. The full process (version bump, changelog, QA, publishing, signing secrets) is in [docs/RELEASING.md](docs/RELEASING.md).

| Platform | Artifacts |
|----------|-----------|
| Linux | `Bothwire_<version>_amd64.deb` · `Bothwire-<version>-1.x86_64.rpm` (Tauri bundles) · `bothwire-ui-linux-x86_64` (Tauri app binary) · `bothwire-linux-x86_64` (`bothwire` CLI) · `bothwire-mcp-linux-x86_64` (MCP server) |
| macOS | `Bothwire_<version>_universal.dmg` · `Bothwire-macos-universal.app.tar.gz` (app) · `bothwire-macos-universal` (`bothwire` CLI) · `bothwire-mcp-macos-universal` (MCP server) |
| Windows | `Bothwire_<version>_x64-setup.exe` (NSIS installer) · `Bothwire_<version>_x64_en-US.msi` (MSI installer) · `bothwire-ui-windows-x86_64.exe` (portable Tauri app) · `bothwire-windows-x86_64.exe` (`bothwire` CLI) · `bothwire-mcp-windows-x86_64.exe` (MCP server) |

Standalone binaries are named `<name>-<os>-<arch>[.exe]` (gh #142). `bothwire` here is the **Rust** CLI — the one `bothwire-mcp` shells out to; the legacy Swift CLI is no longer a release asset. Signing switches on when its secrets are set (gh #139, gh #140); until then builds are unsigned. How to install a downloaded binary and point an MCP client at it: [docs/Install.md](docs/Install.md#prebuilt-downloads).

```bash
cd bothwire-ui && npm run release:bump -- 0.1.0  # version + CHANGELOG; commit via a PR (at 0.1.0 already: CHANGELOG only)
git tag v0.1.0 && git push origin v0.1.0        # → builds a draft release
```

### Setting up a self-hosted runner

Runners are registered per-repo, one directory each. There are three: a **Linux** runner labelled `binate` (Tauri / E2E), a **macOS** runner labelled `binate-mac` (the Rust CLI + MCP build/test, and macOS release builds), and a **Windows** runner labelled `binate-win` (the Tauri Windows build/test).

**Linux runner** (`binate`):

```bash
# 1. Download + extract the runner into a per-repo directory
mkdir ~/actions-runner-binate && cd ~/actions-runner-binate
curl -O -L https://github.com/actions/runner/releases/download/v2.334.0/actions-runner-linux-x64-2.334.0.tar.gz
tar xzf actions-runner-linux-x64-2.334.0.tar.gz

# 2. Register against the repo with the `binate` label. Get a token from
#    Settings → Actions → Runners → New self-hosted runner, or via gh:
#    gh api -X POST repos/<owner>/bothwire/actions/runners/registration-token --jq .token
./config.sh --url https://github.com/<owner>/bothwire --token <TOKEN> --labels binate --unattended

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
TOKEN=$(gh api -X POST repos/<owner>/bothwire/actions/runners/registration-token --jq .token)
./config.sh --url https://github.com/<owner>/bothwire --token "$TOKEN" \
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
#    gh api -X POST repos/<owner>/bothwire/actions/runners/registration-token --jq .token
.\config.cmd --url https://github.com/<owner>/bothwire --token <TOKEN> `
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
- **GTK/WebKit dev libraries:** `libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libpango1.0-dev libudev-dev`
- **E2E tools:** `cargo install tauri-driver`, `sudo apt install webkit2gtk-driver xvfb`

**macOS runner prerequisites** — pre-installed on the Mac:

- **Xcode command-line tools** (`xcode-select --install`) — the linker and SDK Rust and Tauri build against
- **Rust** (stable) and **Node 22**

> **Note:** a GitHub account-level billing block (failed payment or spending limit) pauses **all** Actions dispatch — even to free self-hosted runners.

## License

Copyright 2026 George Chen. Licensed under the [Apache License 2.0](LICENSE).

Release binaries contain third-party software under its own licences; see
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt), which is also inside every installer.
