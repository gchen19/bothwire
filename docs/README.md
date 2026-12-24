# Documentation

New here? Start with the [README](../README.md).

## Using Bothwire

| Document | What it covers |
|---|---|
| [Install](Install.md) | Which file to download, the command line and MCP server on their own, building from source, uninstalling |
| [Installing a release](InstallingARelease.md) | Opening an unsigned build, step by step |
| [MCP server](MCP-Server.md) | Letting Claude Code or another AI agent use your serial devices |
| [Python scripts](PythonScriptingBridge.md) | Automating a session from Python |
| [Protocol dictionaries](protocol-dictionary.md) | Teaching Bothwire to decode your own protocol. Examples are in [samples/](samples) |
| [Upgrading from Binate](Upgrading.md) | For people who used the program under its old name |

For the command line, `bothwire --help` and `bothwire <command> --help` work on every
system. There is also a manual page. `man bothwire` shows it if you installed the `.deb`
or `.rpm`, or used `scripts/install-cli.sh` on Linux or macOS. The `.dmg` does not install
it, and Windows has no `man`; read [its source](bothwire.1) there.

## Working on Bothwire

Start with [CONTRIBUTING.md](../CONTRIBUTING.md).

| Document | What it covers |
|---|---|
| [Architecture](dev/Architecture.md) | Where things are, and how a byte gets from the port to the screen |
| [Browser dev mode](dev/BrowserDevMode.md) | Running the interface in a browser, without Rust |
| [Feature map](dev/FeatureMap.md) | The list of every feature, which the tests walk through |
| [Windows](dev/Windows.md) | Building and testing on Windows |
| [Continuous integration](dev/ContinuousIntegration.md) | What runs on a pull request, and what does not |
| [MCP server](dev/MCP-Server.md) | How it is tested, and what it does on purpose |
| [Modbus testing](dev/ModbusTesting.md) | The layers of Modbus tests, with their [coverage matrix](dev/ModbusTestMatrix.md) and the [real RS485 bus](dev/ModbusHIL-TwoFTDI.md) |
| [Visual regression testing](dev/VisualRegressionTesting.md) | Comparing screenshots, in a container |
| [Releasing](dev/RELEASING.md) | For maintainers: publishing a version |

More, next to the code: [end-to-end tests and the fake device](../bothwire-ui/e2e/README.md),
[recorded device traffic](../bothwire-ui/scenarios/README.md),
[translations](../bothwire-ui/src/i18n/README.md), [the logo](../logo/README.md) and
[the agent benchmark](../bench/README.md).

## Design notes

Why some things are as they are, and ideas that are not built. Each says its status at the top.

| Document | Status |
|---|---|
| [Multi-protocol buses](design/MultiProtocolBuses.md) (SPI, I²C) | Proposal, barely started, not usable |
| [Modbus test firmware](design/ModbusHIL-Firmware.md) | Proposal, not built |
| [Keyboard shortcuts](design/keyboard-shortcut-customization.md) | Built, with some ideas left |
| [Display latency](design/display-latency-optimization.md) | Built, with some ideas left |
