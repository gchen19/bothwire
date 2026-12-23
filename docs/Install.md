# Install — App, CLI, and MCP Server

This guide builds and installs all three Bothwire artifacts from one source tree (`bothwire-ui/`):

| Artifact | What it is | Output |
|---|---|---|
| **Bothwire app** | Cross-platform Tauri GUI (Rust backend + React frontend) | `Bothwire.app` / `.dmg` / `.deb` / `.rpm` / `-setup.exe` / `.msi` |
| **`bothwire` CLI** | Command-line client for the running app, plus `bothwire direct` headless mode | `target/release/bothwire` |
| **`bothwire-mcp`** | MCP server so Claude Code / Claude Desktop / Cursor can drive Bothwire as tool calls | `target/release/bothwire-mcp` |

The CLI and MCP server speak the same Unix-domain socket protocol as the app (`/tmp/bothwire-app.sock`, `/tmp/bothwire-{session-id}.sock`). All three share one Cargo workspace, so a single `cargo build --release` produces all three binaries.

> Reference: [TauriMigration.md](TauriMigration.md) for architecture, [MCP-Server.md](MCP-Server.md) for the full MCP tool list, [WindowsBuildSetup.md](WindowsBuildSetup.md) for the Windows native-build guide (toolchain, IPC abstraction, gotchas, CI).

> Used it under its old name? Your settings are copied on the first start; [Upgrading from Binate](Upgrading.md) lists what you have to change yourself.

## Prebuilt downloads

Each [GitHub Release](https://github.com/gchen19/bothwire/releases) carries installers and standalone binaries, so building from source (the rest of this guide) is optional.

| Platform | Installer | Standalone binaries |
|---|---|---|
| Linux x86_64 | `Bothwire_<version>_amd64.deb` · `Bothwire-<version>-1.x86_64.rpm` | `bothwire-linux-x86_64` · `bothwire-mcp-linux-x86_64` · `bothwire-ui-linux-x86_64` |
| macOS (Apple Silicon and Intel) | `Bothwire_<version>_universal.dmg` | `bothwire-macos-universal` · `bothwire-mcp-macos-universal` |
| Windows x64 | `Bothwire_<version>_x64-setup.exe` · `Bothwire_<version>_x64_en-US.msi` | `bothwire-windows-x86_64.exe` · `bothwire-mcp-windows-x86_64.exe` · `bothwire-ui-windows-x86_64.exe` |

Names follow `<name>-<os>-<arch>[.exe]`; `bothwire` is the Rust CLI. arm64 Linux and Windows are not covered yet (gh #143). The Linux builds need glibc 2.35 or later: Ubuntu 22.04, Debian 12, Fedora 36 or newer.

**Which one do you want?**

- **The installer, if you want the app.** It already contains the CLI and the MCP server — all three are binaries of one Cargo package and the Tauri bundler packages every one of them. The `.deb` and `.rpm` install `/usr/bin/bothwire-ui`, `/usr/bin/bothwire` and `/usr/bin/bothwire-mcp`, so both are on `PATH`. On macOS they are inside the app, at `/Applications/Bothwire.app/Contents/MacOS/bothwire` and `bothwire-mcp`: point your MCP config there, or link them into `/usr/local/bin`. The Windows installers come from the same bundler; expect `bothwire.exe` and `bothwire-mcp.exe` beside `bothwire-ui.exe` in the install directory, which is **not** on `PATH` — point your MCP config at the full path, or use the standalone downloads.
- **The standalone binaries, for a headless or CLI-only machine** — a CI box, a Raspberry-Pi-style gateway, a server with a device on a USB port and no desktop. On Linux they need only `libudev` and glibc; none of the GTK/WebKit stack the app links.

### Install the standalone CLI + MCP server

Install them **under their plain names, in the same directory**. `bothwire-mcp` starts headless sessions by running `bothwire`, which it looks for next to itself and then on `PATH` — it will not find a file called `bothwire-linux-x86_64`.

```bash
TAG=v0.1.0
PLATFORM=linux-x86_64      # macOS, either architecture: macos-universal
BASE=https://github.com/gchen19/bothwire/releases/download/$TAG
curl -fLO $BASE/bothwire-$PLATFORM -O $BASE/bothwire-mcp-$PLATFORM -O $BASE/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS      # macOS: shasum -a 256 -c --ignore-missing SHA256SUMS
sudo install -m 0755 bothwire-$PLATFORM     /usr/local/bin/bothwire
sudo install -m 0755 bothwire-mcp-$PLATFORM /usr/local/bin/bothwire-mcp
bothwire --version && bothwire-mcp --version
```

```powershell
# Windows
$tag  = 'v0.1.0'
$base = "https://github.com/gchen19/bothwire/releases/download/$tag"
$dir  = "$env:LOCALAPPDATA\Programs\Bothwire"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Invoke-WebRequest "$base/bothwire-windows-x86_64.exe"     -OutFile "$dir\bothwire.exe"
Invoke-WebRequest "$base/bothwire-mcp-windows-x86_64.exe" -OutFile "$dir\bothwire-mcp.exe"
& "$dir\bothwire.exe" --version
# Compare against the matching lines of SHA256SUMS:
Get-FileHash "$dir\bothwire.exe", "$dir\bothwire-mcp.exe" -Algorithm SHA256
```

Then point your MCP client at the installed path — [section 4](#4-wire-up-the-mcp-server) on macOS/Linux, and on Windows:

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "C:\\Users\\<you>\\AppData\\Local\\Programs\\Bothwire\\bothwire-mcp.exe"
    }
  }
}
```

> **The downloads are not code-signed yet** (gh #139 macOS, gh #140 Windows); the first-launch steps for each platform are in [InstallingARelease.md](InstallingARelease.md). On macOS a binary fetched with a browser is quarantined and Gatekeeper refuses to run it — which an MCP client reports only as a server that failed to connect. Fetching with `curl` as above does not set the quarantine flag; if you used a browser, clear it with `xattr -d com.apple.quarantine /usr/local/bin/bothwire /usr/local/bin/bothwire-mcp`. On Windows, SmartScreen may warn the first time a downloaded `.exe` is run interactively.

## 1. Prerequisites

Install once per machine.

### macOS

```bash
xcode-select --install                 # provides clang / linker
brew install node rustup-init
rustup-init -y                         # stable toolchain
```

### Linux (Debian / Ubuntu)

```bash
sudo apt update
sudo apt install -y \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev pkg-config build-essential curl wget file
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
curl -fsSL https://deb.nodesource.com/setup_20.x | sudo -E bash -
sudo apt install -y nodejs
```

### Windows

See [WindowsBuildSetup.md](WindowsBuildSetup.md) for the full native-build guide (toolchain, IPC backend, gotchas, CI). Short version: install **Visual Studio 2022 Build Tools (C++ workload)**, **Rust (MSVC toolchain) via rustup**, and **Node.js 22**.

## 2. Build everything

From the repo root:

```bash
cd bothwire-ui
npm install              # frontend deps; run it again after pulling changes
```

### 2a. Build the GUI app

```bash
# from bothwire-ui/
npx tauri build
```

`npx tauri build` runs `npm run build` (Vite) and then `cargo build --release`, producing the bundled installer for the host platform:

| Platform | Output |
|---|---|
| macOS | `src-tauri/target/release/bundle/macos/Bothwire.app` and `.../dmg/Bothwire_<version>_<arch>.dmg` |
| Linux | `src-tauri/target/release/bundle/deb/Bothwire_<version>_amd64.deb` and `.../rpm/Bothwire-<version>-1.x86_64.rpm` |
| Windows | `src-tauri\target\release\bundle\nsis\Bothwire_<version>_x64-setup.exe` and `...\msi\Bothwire_<version>_x64_en-US.msi` |

On Linux this also tries an AppImage, which releases do not ship and which can
fail (gh #141); `npx tauri build --bundles deb,rpm` skips it.

### 2b. Build the CLI and MCP server

The CLI and MCP server are extra binaries in the same Cargo manifest. `cargo build --release` builds the lot in one shot:

```bash
# from bothwire-ui/src-tauri/
cargo build --release --bin bothwire --bin bothwire-mcp
```

Outputs:

- `bothwire-ui/src-tauri/target/release/bothwire`
- `bothwire-ui/src-tauri/target/release/bothwire-mcp`

> Tip: if you already ran `npx tauri build`, both binaries are already built — `cargo build --release --bin ...` is only needed when you want them without a full GUI bundle.

## 3. Install

### 3a. Install the app

**macOS:**

```bash
cp -R src-tauri/target/release/bundle/macos/Bothwire.app /Applications/
```

**Linux:**

```bash
sudo apt install ./src-tauri/target/release/bundle/deb/Bothwire_*_amd64.deb   # Debian, Ubuntu
sudo dnf install ./src-tauri/target/release/bundle/rpm/Bothwire-*.x86_64.rpm  # Fedora
```

**Windows:** double-click the `.msi`, or run `msiexec /i Bothwire_<version>_x64_en-US.msi /qb`.

### 3b. Install the CLI and MCP server

```bash
# from bothwire-ui/src-tauri/
sudo install -m 0755 target/release/bothwire     /usr/local/bin/bothwire
sudo install -m 0755 target/release/bothwire-mcp /usr/local/bin/bothwire-mcp
```

(Pick any directory on your `PATH`; `/usr/local/bin` is a sensible default on macOS/Linux. On Windows, copy the `.exe` files into a directory listed in `%PATH%`.)

Generate shell completions for the CLI (optional):

```bash
bothwire completions zsh  | sudo tee /usr/local/share/zsh/site-functions/_bothwire >/dev/null
bothwire completions bash | sudo tee /usr/local/etc/bash_completion.d/bothwire >/dev/null
bothwire completions fish > ~/.config/fish/completions/bothwire.fish
```

## 4. Wire up the MCP server

`bothwire-mcp` requires the Bothwire app **or** a `bothwire direct <port>` headless session to be running — it speaks to them through `/tmp/bothwire-app.sock`.

### Claude Code

Add this to `~/.claude.json` (or a project-scoped `.mcp.json`):

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp",
      "args": []
    }
  }
}
```

Restart Claude Code. The `mcp__bothwire__*` tools should appear in `/mcp` — see [MCP-Server.md](MCP-Server.md) for the full list and the `core`/`full` tool profiles.

### Claude Desktop

Edit `~/Library/Application Support/Claude/claude_desktop_config.json` (macOS) or the equivalent on Windows/Linux:

```json
{
  "mcpServers": {
    "bothwire": {
      "command": "/usr/local/bin/bothwire-mcp"
    }
  }
}
```

Restart Claude Desktop.

## 5. Verify

```bash
bothwire --version                    # CLI prints version
bothwire ports                        # lists available serial ports
open -a Bothwire                      # macOS — launches the app
bothwire-mcp --version                # MCP server is on PATH (with no arguments it waits for an MCP client)
```

In Claude Code, run `/mcp` and confirm `bothwire` is connected. Then ask the agent to call `mcp__bothwire__ports_list` — it should return the same list as `bothwire ports`.

## 6. Uninstall

```bash
sudo rm /usr/local/bin/bothwire /usr/local/bin/bothwire-mcp
sudo rm -f /usr/local/share/zsh/site-functions/_bothwire \
           /usr/local/etc/bash_completion.d/bothwire \
           ~/.config/fish/completions/bothwire.fish
rm -rf /Applications/Bothwire.app                     # macOS
sudo apt remove bothwire                              # Linux .deb (.rpm: sudo dnf remove bothwire)
```

Your settings stay in `~/Library/Application Support/bothwire` (macOS), `~/.config/bothwire` (Linux) or `%APPDATA%\bothwire` (Windows). Remove that folder if you want a clean slate; if a `binate` folder from an older version is still beside it, remove that too, or the next start copies it again.
