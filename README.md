<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: light)" srcset="logo/bothwire-icon-light.svg">
    <source media="(prefers-reduced-motion: reduce)" srcset="logo/bothwire-icon.svg">
    <source media="(prefers-color-scheme: light)" srcset="logo/bothwire-icon-animated-light.gif">
    <img src="logo/bothwire-icon-animated.gif" alt="" width="96">
  </picture>
</p>

<h1 align="center">Bothwire</h1>

<p align="center">
  A serial terminal for people and AI agents. macOS, Windows and Linux.
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/images/bothwire-light.png">
    <img src="docs/images/bothwire-dark.png" alt="Bothwire connected to a modem, with the terminal, the hex view and the decoded AT commands side by side">
  </picture>
</p>

Bothwire talks to microcontrollers, modems, GPS receivers, PLCs and anything else with a
serial port. It is a desktop app, a command line (`bothwire`) and an
[MCP](https://modelcontextprotocol.io) server (`bothwire-mcp`). All three can use the same
session at the same time, so you can watch what a script or an AI agent does to your
device, and type into it yourself.

The name is both wires, TX and RX, and both users of a port, a person and an agent.

> **Status:** the first pre-release is 0.1.0-1. It has not been tested on real boards
> yet, only on Linux with emulated USB adapters. On macOS and Windows it has not been
> tried with a serial device. Until it is on the
> [Releases page](https://github.com/gchen19/bothwire/releases),
> [build it from source](docs/Install.md#build-from-source). Builds are **not signed**, so
> macOS and Windows warn you the first time.

## Install

Download the file for your system from the
[Releases page](https://github.com/gchen19/bothwire/releases).

**macOS** 12.3 or later, Apple silicon and Intel: `Bothwire_<version>_universal.dmg`

1. Drag **Bothwire** to **Applications** and open it. macOS blocks it. Click **Done**.
2. In **System Settings → Privacy & Security**, scroll to **Security**, click **Open
   Anyway**, and confirm with your password.

On macOS 14 and earlier, Control-click the app and choose **Open** instead.

**Windows** 10 and 11, x64: `Bothwire_<version>_x64-setup.exe`

1. If the browser warns about the download, choose **Keep**.
2. Run it. When "Windows protected your PC" appears, click **More info → Run anyway**.

**Linux** x86_64, with glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36):

```bash
sudo apt install ./Bothwire_*_amd64.deb      # Debian, Ubuntu
sudo dnf install ./Bothwire-*.x86_64.rpm     # Fedora
sudo usermod -aG dialout $USER               # access to serial ports; then log out and in
```

More: [checking the download](docs/InstallingARelease.md),
[the command line and MCP server on their own](docs/Install.md#standalone-cli-and-mcp-server),
[uninstalling](docs/Install.md#uninstall).

## Quick start

**App.** Open Bothwire, pick your port on the start screen or click **New Connection**,
choose the speed and connect. **Hex**, **Decoder** and **Script** in the toolbar open the
other panes. No device? Choose a local shell to look around.

**Command line.** On Linux it is ready to use. On macOS and Windows,
[put it on your `PATH`](docs/Install.md#prebuilt-downloads) first.
Find your device, then talk to it:

```bash
bothwire ports
bothwire direct /dev/ttyUSB0 --baud 115200
```

While a session is open, here or in the app, use it from another terminal.
`receive` looks at what came after the send:

```bash
bothwire send 'AT\r\n'
bothwire receive --wait-for OK --timeout 5
bothwire hex dump
```

**AI agents.** With [Claude Code](https://code.claude.com/docs):

```bash
claude mcp add bothwire -s user -- /usr/bin/bothwire-mcp
```

Other MCP clients take an entry like this:

```json
{ "mcpServers": { "bothwire": { "command": "/usr/bin/bothwire-mcp" } } }
```

On macOS the path is `/Applications/Bothwire.app/Contents/MacOS/bothwire-mcp`. Then ask,
for example, "List my serial ports and read the firmware version of the modem at 115200
baud." The agent can send anything to your device, so read
[Safety](docs/MCP-Server.md#safety) first.

## Features

- **Sessions:** serial ports, SSH and local shells, in tabs or a sidebar, with saved
  profiles. A device that was unplugged is found again, even under a new port name. A shell
  shows the folder it is in.
- **Hex view** of both directions, with colours you can choose.
- **Decoders:** AT commands, NMEA 0183, Modbus RTU and ASCII, binary frames, and
  [your own protocols](docs/protocol-dictionary.md) described in JSON.
- **File transfer:** XMODEM (CRC or checksum), YMODEM and ZMODEM, and plain text files.
- **Automation:** macros, and [Python scripts](docs/PythonScriptingBridge.md) with an editor,
  pause, single step, and batch runs with a report.
- **Modbus client** (RTU, ASCII, TCP, RTU over TCP) with polling, and a TCP simulator.
- **Router:** connects two serial ports and shows the traffic between them.
- **Logs** to text files, with or without times, and a list of who did what in a session.
- Dark and light themes, English and Spanish, and shortcuts you can change.

Not included: SPI and I²C, and arm64 builds for Linux and Windows.

## More

- [Documentation](docs/README.md) and [changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md): no hardware needed
- [Report a security problem](SECURITY.md)
- Used the program as Binate? See [Upgrading](docs/Upgrading.md).

Bothwire is free software under the [Apache License 2.0](LICENSE), with parts by others
listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
