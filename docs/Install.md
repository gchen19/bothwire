# Install the app, the CLI and the MCP server

Bothwire is three programs built from one source tree:

| Program | What it is |
|---|---|
| **Bothwire** (`bothwire-ui`) | The desktop app |
| **`bothwire`** | The command line: drives the running app, or opens a port by itself |
| **`bothwire-mcp`** | The MCP server that lets an AI agent use serial devices |

The app's installer contains all three. This page covers what the installers do
not: the standalone programs, a build from source, and removing everything. To
install the app itself, read [Installing a release](InstallingARelease.md). If
you used Bothwire under its old name, read [Upgrading from Binate](Upgrading.md).

## Prebuilt downloads

Releases are on the [Releases page](https://github.com/gchen19/bothwire/releases).
Until the first one is published, [build from source](#build-from-source).

| System | Installer | Standalone programs |
|---|---|---|
| macOS 12.3 or later, Apple silicon and Intel | `Bothwire_<version>_universal.dmg` | `bothwire-macos-universal`, `bothwire-mcp-macos-universal` |
| Windows 10 and 11, x64 | `Bothwire_<version>_x64-setup.exe` or `Bothwire_<version>_x64_en-US.msi` | `bothwire-windows-x86_64.exe`, `bothwire-mcp-windows-x86_64.exe`, `bothwire-ui-windows-x86_64.exe` |
| Linux x86_64 with glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36) | `Bothwire_<version>_amd64.deb` or `Bothwire-<version>-1.x86_64.rpm` | `bothwire-linux-x86_64`, `bothwire-mcp-linux-x86_64`, `bothwire-ui-linux-x86_64` |

There are no builds for Linux or Windows on arm64
([#143](https://github.com/gchen19/bothwire/issues/143)). Nothing is code-signed
yet; [Installing a release](InstallingARelease.md) has the steps macOS and
Windows ask for.

**Where the installers put the CLI and the MCP server:**

- Linux: `/usr/bin/bothwire` and `/usr/bin/bothwire-mcp`, which are on `PATH`. `man bothwire`
  shows the manual.
- macOS: inside the app, in `/Applications/Bothwire.app/Contents/MacOS/`. They
  are not on `PATH`. To use them from a terminal:

  ```bash
  sudo mkdir -p /usr/local/bin
  sudo ln -s /Applications/Bothwire.app/Contents/MacOS/bothwire     /usr/local/bin/bothwire
  sudo ln -s /Applications/Bothwire.app/Contents/MacOS/bothwire-mcp /usr/local/bin/bothwire-mcp
  ```

- Windows: in `%LOCALAPPDATA%\Bothwire` with the `-setup.exe`, or in
  `C:\Program Files\Bothwire` with the `.msi`, unless you chose another directory.
  It is not on `PATH`. To use them from a terminal, search the Start menu for
  **Edit environment variables for your account**, add the directory to **Path**,
  and open a new terminal.

On Windows, choose either the `-setup.exe` (installs for you only) or the `.msi`
(installs for every user). Do not install both.

## Standalone CLI and MCP server

For a machine without a desktop, such as a test server with a device on a USB
port. On Linux they need only glibc and `libudev`.

Install both **under their plain names, in the same directory**. `bothwire-mcp`
opens ports by running `bothwire`, which it looks for beside itself and then on
`PATH`. It does not look for `bothwire-linux-x86_64`.

macOS:

```bash
BASE=https://github.com/gchen19/bothwire/releases/download/v0.1.0-1
curl -fLO $BASE/bothwire-macos-universal -O $BASE/bothwire-mcp-macos-universal -O $BASE/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS
sudo mkdir -p /usr/local/bin
sudo install -m 0755 bothwire-macos-universal     /usr/local/bin/bothwire
sudo install -m 0755 bothwire-mcp-macos-universal /usr/local/bin/bothwire-mcp
```

Linux:

```bash
BASE=https://github.com/gchen19/bothwire/releases/download/v0.1.0-1
curl -fLO $BASE/bothwire-linux-x86_64 -O $BASE/bothwire-mcp-linux-x86_64 -O $BASE/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS
sudo install -m 0755 bothwire-linux-x86_64     /usr/local/bin/bothwire
sudo install -m 0755 bothwire-mcp-linux-x86_64 /usr/local/bin/bothwire-mcp
```

Windows (PowerShell):

```powershell
$tag  = 'v0.1.0-1'
$base = "https://github.com/gchen19/bothwire/releases/download/$tag"
$dir  = "$env:LOCALAPPDATA\Programs\Bothwire-cli"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Invoke-WebRequest "$base/bothwire-windows-x86_64.exe"     -OutFile "$dir\bothwire.exe"
Invoke-WebRequest "$base/bothwire-mcp-windows-x86_64.exe" -OutFile "$dir\bothwire-mcp.exe"
# Compare with the matching lines of the release's SHA256SUMS file:
Get-FileHash "$dir\bothwire.exe", "$dir\bothwire-mcp.exe" -Algorithm SHA256
```

A file downloaded with a browser on macOS is quarantined, and an MCP client then
reports only that the server failed to connect. Files fetched with `curl` are not.
[Installing a release](InstallingARelease.md) shows how to clear the mark.

## Build from source

First install the tools listed in
[CONTRIBUTING.md](../CONTRIBUTING.md#set-up-your-machine). Then:

```bash
git clone https://github.com/gchen19/bothwire.git
cd bothwire/bothwire-ui
npm ci
npx tauri build
```

On Linux, make the last command `npx tauri build --bundles deb,rpm`.

The first build compiles several hundred Rust crates and takes a while. The
results are under `bothwire-ui/src-tauri/target/release/`:

| System | Installer |
|---|---|
| macOS | `bundle/macos/Bothwire.app`, `bundle/dmg/Bothwire_<version>_<arch>.dmg` |
| Linux | `bundle/deb/Bothwire_<version>_amd64.deb`, `bundle/rpm/Bothwire-<version>-1.x86_64.rpm` |
| Windows | `bundle\nsis\Bothwire_<version>_x64-setup.exe`, `bundle\msi\Bothwire_<version>_x64_en-US.msi` |

An app you built yourself is not quarantined, so macOS opens it without a warning.

### Only the CLI and the MCP server

You need Rust, and on Linux the packages listed in
[CONTRIBUTING.md](../CONTRIBUTING.md#set-up-your-machine), but not Node. From the
repository root, on macOS or Linux:

```bash
./scripts/install-cli.sh
./scripts/install-mcp.sh
```

The first installs `bothwire`, its shell completions and the manual page. The second
installs `bothwire-mcp` and registers it with Claude Code if you have it.

Both install to `/usr/local` and use `sudo` only when that is not writable. For
your home directory instead, add `--prefix "$HOME/.local"`. To install the MCP
server without touching Claude Code, run `REGISTER=0 ./scripts/install-mcp.sh`.

On Windows:

```powershell
cd bothwire-ui\src-tauri
cargo build --release --bin bothwire --bin bothwire-mcp
```

Then copy `target\release\bothwire.exe` and `bothwire-mcp.exe` to one directory
of your choice. An MCP client should point at that copy, not into `target`,
which `cargo clean` deletes.

## Next steps

- Check the CLI: `bothwire --version`, then `bothwire ports`.
- Connect an AI agent: [MCP server](MCP-Server.md).
- Write test scripts in Python: [Python scripting](PythonScriptingBridge.md).

## Uninstall

- macOS: delete `/Applications/Bothwire.app`.
- Linux: `sudo apt remove bothwire` or `sudo dnf remove bothwire`.
- Windows: **Settings → Apps → Installed apps → Bothwire → Uninstall**.
- Installed with the scripts: `./scripts/uninstall-cli.sh` and
  `./scripts/uninstall-mcp.sh`.
- Copied by hand: delete the two programs, and remove the server from your MCP
  client's configuration.

Your settings stay in `~/Library/Application Support/bothwire` (macOS),
`~/.config/bothwire` (Linux) or `%APPDATA%\bothwire` (Windows). Delete that
folder too if you do not want them. If a `binate` folder from an older version is
beside it, delete that as well, or the next start copies it again.
