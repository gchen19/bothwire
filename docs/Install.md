# Install — App, CLI, and MCP Server

This guide builds and installs all three Binate artifacts from one source tree (`binate-ui/`):

| Artifact | What it is | Output |
|---|---|---|
| **Binate app** | Cross-platform Tauri GUI (Rust backend + React frontend) | `Binate.app` / `.dmg` / `.deb` / `.AppImage` / `.msi` |
| **`binate` CLI** | Command-line client for the running app, plus `binate direct` headless mode | `target/release/binate` |
| **`binate-mcp`** | MCP server so Claude Code / Claude Desktop / Cursor can drive Binate as tool calls | `target/release/binate-mcp` |

The CLI and MCP server speak the same Unix-domain socket protocol as the app (`/tmp/binate-app.sock`, `/tmp/binate-{session-id}.sock`). All three share one Cargo workspace, so a single `cargo build --release` produces all three binaries.

> Reference: [TauriMigration.md](TauriMigration.md) for architecture, [MCP-Server.md](MCP-Server.md) for the full MCP tool list, [WindowsBuildSetup.md](WindowsBuildSetup.md) for the Windows native-build guide (toolchain, IPC abstraction, gotchas, CI).

## Prebuilt downloads

Each [GitHub Release](https://github.com/gchen19/Binate/releases) carries installers and standalone binaries, so building from source (the rest of this guide) is optional.

| Platform | Installer | Standalone binaries |
|---|---|---|
| Linux x86_64 | `Binate_<version>_amd64.deb` · `Binate-<version>-1.x86_64.rpm` | `binate-linux-x86_64` · `binate-mcp-linux-x86_64` · `binate-ui-linux-x86_64` |
| macOS (Apple Silicon) | `Binate_<version>_aarch64.dmg` | `binate-macos-aarch64` · `binate-mcp-macos-aarch64` |
| Windows x64 | `Binate_<version>_x64-setup.exe` · `Binate_<version>_x64_en-US.msi` | `binate-windows-x86_64.exe` · `binate-mcp-windows-x86_64.exe` · `binate-ui-windows-x86_64.exe` |

Names follow `<name>-<os>-<arch>[.exe]`; `binate` is the Rust CLI. One build per platform today — Intel Macs and arm64 Linux are not covered (gh #143).

**Which one do you want?**

- **The installer, if you want the app.** It already contains the CLI and the MCP server — all three are binaries of one Cargo package and the Tauri bundler packages every one of them. Verified for the `.deb`, which installs `/usr/bin/binate-ui`, `/usr/bin/binate` and `/usr/bin/binate-mcp`, so both are on `PATH` straight after `dpkg -i`. The Windows installers come from the same bundler; expect `binate.exe` and `binate-mcp.exe` beside `binate-ui.exe` in the install directory, which is **not** on `PATH` — point your MCP config at the full path, or use the standalone downloads.
- **The standalone binaries, for a headless or CLI-only machine** — a CI box, a Raspberry-Pi-style gateway, a server with a device on a USB port and no desktop. On Linux they need only `libudev` and glibc; none of the GTK/WebKit stack the app links.

### Install the standalone CLI + MCP server

Install them **under their plain names, in the same directory**. `binate-mcp` starts headless sessions by running `binate`, which it looks for next to itself and then on `PATH` — it will not find a file called `binate-linux-x86_64`.

```bash
# Linux — on macOS substitute `macos` for `linux`. `aarch64` on Apple Silicon.
TAG=v0.1.0
ARCH=x86_64
BASE=https://github.com/gchen19/Binate/releases/download/$TAG
curl -fLO $BASE/binate-linux-$ARCH -O $BASE/binate-mcp-linux-$ARCH -O $BASE/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS      # macOS: shasum -a 256 -c --ignore-missing SHA256SUMS
sudo install -m 0755 binate-linux-$ARCH     /usr/local/bin/binate
sudo install -m 0755 binate-mcp-linux-$ARCH /usr/local/bin/binate-mcp
binate --version
```

```powershell
# Windows
$tag  = 'v0.1.0'
$base = "https://github.com/gchen19/Binate/releases/download/$tag"
$dir  = "$env:LOCALAPPDATA\Programs\Binate"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Invoke-WebRequest "$base/binate-windows-x86_64.exe"     -OutFile "$dir\binate.exe"
Invoke-WebRequest "$base/binate-mcp-windows-x86_64.exe" -OutFile "$dir\binate-mcp.exe"
& "$dir\binate.exe" --version
# Compare against the matching lines of SHA256SUMS:
Get-FileHash "$dir\binate.exe", "$dir\binate-mcp.exe" -Algorithm SHA256
```

Then point your MCP client at the installed path — [section 4](#4-wire-up-the-mcp-server) on macOS/Linux, and on Windows:

```json
{
  "mcpServers": {
    "binate": {
      "command": "C:\\Users\\<you>\\AppData\\Local\\Programs\\Binate\\binate-mcp.exe"
    }
  }
}
```

> **The downloads are not code-signed yet** (gh #139 macOS, gh #140 Windows); the first-launch steps for each platform are in [InstallingARelease.md](InstallingARelease.md). On macOS a binary fetched with a browser is quarantined and Gatekeeper refuses to run it — which an MCP client reports only as a server that failed to connect. Fetching with `curl` as above does not set the quarantine flag; if you used a browser, clear it with `xattr -d com.apple.quarantine /usr/local/bin/binate /usr/local/bin/binate-mcp`. On Windows, SmartScreen may warn the first time a downloaded `.exe` is run interactively.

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
cd binate-ui
npm install              # frontend deps (Tauri's build also runs this, but caching it speeds up later builds)
```

### 2a. Build the GUI app

```bash
# from binate-ui/
npx tauri build
```

`npx tauri build` runs `npm run build` (Vite) and then `cargo build --release`, producing the bundled installer for the host platform:

| Platform | Output |
|---|---|
| macOS | `src-tauri/target/release/bundle/macos/Binate.app` and `.../dmg/Binate_<version>_<arch>.dmg` |
| Linux | `src-tauri/target/release/bundle/deb/binate-ui_<version>_amd64.deb`, `.../appimage/binate-ui_<version>_amd64.AppImage` |
| Windows | `src-tauri\target\release\bundle\msi\Binate_<version>_x64_en-US.msi` |

### 2b. Build the CLI and MCP server

The CLI and MCP server are extra binaries in the same Cargo manifest. `cargo build --release` builds the lot in one shot:

```bash
# from binate-ui/src-tauri/
cargo build --release --bin binate --bin binate-mcp
```

Outputs:

- `binate-ui/src-tauri/target/release/binate`
- `binate-ui/src-tauri/target/release/binate-mcp`

> Tip: if you already ran `npx tauri build`, both binaries are already built — `cargo build --release --bin ...` is only needed when you want them without a full GUI bundle.

## 3. Install

### 3a. Install the app

**macOS:**

```bash
cp -R src-tauri/target/release/bundle/macos/Binate.app /Applications/
```

**Linux:**

```bash
sudo dpkg -i src-tauri/target/release/bundle/deb/binate-ui_*_amd64.deb
# or run the AppImage directly:
chmod +x src-tauri/target/release/bundle/appimage/binate-ui_*_amd64.AppImage
./src-tauri/target/release/bundle/appimage/binate-ui_*_amd64.AppImage
```

**Windows:** double-click the `.msi`, or run `msiexec /i Binate_<version>_x64_en-US.msi /qb`.

### 3b. Install the CLI and MCP server

```bash
# from binate-ui/src-tauri/
sudo install -m 0755 target/release/binate     /usr/local/bin/binate
sudo install -m 0755 target/release/binate-mcp /usr/local/bin/binate-mcp
```

(Pick any directory on your `PATH`; `/usr/local/bin` is a sensible default on macOS/Linux. On Windows, copy the `.exe` files into a directory listed in `%PATH%`.)

Generate shell completions for the CLI (optional):

```bash
binate completions zsh  | sudo tee /usr/local/share/zsh/site-functions/_binate >/dev/null
binate completions bash | sudo tee /usr/local/etc/bash_completion.d/binate >/dev/null
binate completions fish > ~/.config/fish/completions/binate.fish
```

## 4. Wire up the MCP server

`binate-mcp` requires the Binate app **or** a `binate direct <port>` headless session to be running — it speaks to them through `/tmp/binate-app.sock`.

### Claude Code

Add this to `~/.claude.json` (or a project-scoped `.mcp.json`):

```json
{
  "mcpServers": {
    "binate": {
      "command": "/usr/local/bin/binate-mcp",
      "args": []
    }
  }
}
```

Restart Claude Code. The `mcp__binate__*` tools should appear in `/mcp` — see [MCP-Server.md](MCP-Server.md) for the full list and the `core`/`full` tool profiles.

### Claude Desktop

Edit `~/Library/Application Support/Claude/claude_desktop_config.json` (macOS) or the equivalent on Windows/Linux:

```json
{
  "mcpServers": {
    "binate": {
      "command": "/usr/local/bin/binate-mcp"
    }
  }
}
```

Restart Claude Desktop.

## 5. Verify

```bash
binate --version                      # CLI prints version
binate ports                          # lists available serial ports
open -a Binate                        # macOS — launches the app
command -v binate-mcp                 # MCP server is on PATH (the binary speaks stdio MCP — running it directly will hang waiting for an `initialize` request, which is expected)
```

In Claude Code, run `/mcp` and confirm `binate` is connected. Then ask the agent to call `mcp__binate__ports_list` — it should return the same list as `binate ports`.

## 6. Uninstall

```bash
sudo rm /usr/local/bin/binate /usr/local/bin/binate-mcp
sudo rm -f /usr/local/share/zsh/site-functions/_binate \
           /usr/local/etc/bash_completion.d/binate \
           ~/.config/fish/completions/binate.fish
rm -rf /Applications/Binate.app                       # macOS
sudo dpkg -r binate-ui                                # Linux .deb
```

CLI defaults persist at `~/.config/binate/cli.json`; remove it manually if you want a clean slate.
