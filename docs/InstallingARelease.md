# Installing a release

Download the installer or binary for your platform from the release page.
Release builds are **not code-signed yet**, so macOS and Windows warn the
first time you open one. The steps below get past each warning, and every
release's notes repeat them under "Installing". To install the standalone CLI
and MCP server and wire them into an MCP client, see
[Install.md](Install.md#prebuilt-downloads).

The `<!-- begin:… -->` / `<!-- end:… -->` markers in this file are read by
`scripts/release/install-notes.sh`, which copies the sections that apply into
every release's notes. Keep them when you edit.

<!-- begin:verify -->
### Check the download

Every release has a `SHA256SUMS` file. Put it next to what you downloaded and
check the hash before installing:

- Linux: `sha256sum -c SHA256SUMS --ignore-missing`
- macOS: `shasum -a 256 -c SHA256SUMS --ignore-missing`
- Windows (PowerShell): `Get-FileHash <file> -Algorithm SHA256`, then compare
  with its line in `SHA256SUMS`
<!-- end:verify -->

<!-- begin:macos-unsigned -->
### macOS

The app is not notarized by Apple, so the first launch is blocked with
"Apple could not verify "Binate" is free of malware".

1. Open the `.dmg` and drag **Binate** to **Applications**.
2. Open it once. When macOS blocks it, click **Done**.
3. Open **System Settings → Privacy & Security**, scroll to **Security**, and
   click **Open Anyway** next to the message about Binate.
4. Click **Open Anyway** again and enter your password. macOS remembers the
   choice, so later launches open normally.

On macOS 14 and earlier, Control-click the app in Applications and choose
**Open** instead of steps 2–4.

From a terminal, this does the same thing:

```bash
xattr -dr com.apple.quarantine /Applications/Binate.app
```

**Standalone binaries** (`binate-macos-universal`, `binate-mcp-macos-universal`):
a file downloaded in a browser is quarantined and macOS refuses to run it,
which an MCP client reports only as a server that failed to connect. Install
them under their plain names, side by side, and clear the flag:

```bash
sudo install -m 0755 binate-macos-universal     /usr/local/bin/binate
sudo install -m 0755 binate-mcp-macos-universal /usr/local/bin/binate-mcp
sudo xattr -d com.apple.quarantine /usr/local/bin/binate /usr/local/bin/binate-mcp
```

Files fetched with `curl` or `gh release download` are not quarantined, and
`xattr` then reports that there is no such attribute, which is harmless.
<!-- end:macos-unsigned -->

<!-- begin:windows-unsigned -->
### Windows

The installers are not signed, so Microsoft Defender SmartScreen shows
"Windows protected your PC" when you run one.

1. If your browser warns that the file "isn't commonly downloaded", choose
   **Keep** (in Edge: **…** → **Keep** → **Show more** → **Keep anyway**).
2. Run the `-setup.exe` or the `.msi`. When SmartScreen appears, click
   **More info**, then **Run anyway**.

**Standalone binaries** (`binate-windows-x86_64.exe` and
`binate-mcp-windows-x86_64.exe`): if Windows blocks one or warns when it runs,
clear the downloaded-from-the-internet mark once:

```powershell
Unblock-File .\binate.exe, .\binate-mcp.exe
```

Or right-click the file → **Properties** → tick **Unblock** → **OK**.
<!-- end:windows-unsigned -->

<!-- begin:linux -->
### Linux

Linux packages are not signed; the `SHA256SUMS` check above is the integrity
check.

- Debian 12 / Ubuntu 22.04 or later: `sudo apt install ./Binate_*_amd64.deb`
- Fedora: `sudo dnf install ./Binate-*.x86_64.rpm`
- Standalone binaries: `sudo install -m 0755 binate-linux-x86_64 /usr/local/bin/binate`,
  and the same for `binate-mcp`. They need glibc 2.35 or later (`ldd --version`)
  and `libudev`, but no desktop.

Opening a serial port needs your user in the `dialout` group (`uucp` on
Arch): `sudo usermod -aG dialout $USER`, then log out and back in.
<!-- end:linux -->
