# Upgrading from Binate

Bothwire was called Binate until version 0.1.0. This page is for people who built and used it under that name.

## Before you start Bothwire

Quit the Binate app and stop any `binate direct` session. Old and new builds do not see each other's sessions, and a port that one holds is busy for the other. If one is still running, the MCP tools `health` and `sessions_discover` say so under `old_version`.

## What moves by itself

The first time you start the app, the `bothwire` command or the MCP server, it copies your whole config folder: settings, profiles, macros, decoders, Modbus clients and CLI defaults.

| | From | To |
|---|---|---|
| macOS | `~/Library/Application Support/binate` | `~/Library/Application Support/bothwire` |
| Linux | `~/.config/binate` | `~/.config/bothwire` |
| Windows | `%APPDATA%\binate` | `%APPDATA%\bothwire` |

- The old folder is never changed. Delete it when you no longer need it.
- It happens once. What you change in Binate afterwards is not picked up.
- If a `bothwire` folder with files in it already exists, nothing is copied.
- Settings that hold the path of something in the old folder point to the copy.
- Symbolic links that lead out of the folder are left out, and named in the message.
- The list of running headless sessions is left out, because it belongs to the old build.
- If the copy fails, Bothwire says why, starts with defaults and tries again the next time. If you saved anything in the meantime, it is kept beside the config folder in `bothwire-before-import-<date>`.
- `sudo bothwire` does not copy your folder. Start it once as yourself.

The copy is skipped when `BOTHWIRE_SETTINGS_FILE`, `BOTHWIRE_MCP_REGISTRY` or `BOTHWIRE_SOCKET_DIR` is set, because tests use those to stay away from your files.

## What you need to change

- **Command line and MCP server.** Run `./scripts/install-cli.sh` and `./scripts/install-mcp.sh`. They print the commands that remove the old programs, completions, man page and Claude Code registration, and remove nothing themselves.
- **Claude Code permission rules** that name `mcp__binate__*`: the tools are now `mcp__bothwire__*`. Other MCP clients need the new server name and path in their config.
- **Python scripts**: `from binate import Binate` is now `from bothwire import Bothwire`. Reinstall the package with `pip install -e python`.
- **Shell scripts**: `binate` is now `bothwire`, `BINATE_*` variables are `BOTHWIRE_*`, and sockets are `/tmp/bothwire-*.sock`. The old names are not accepted.
- **The old app**: delete `Binate.app`, or uninstall Binate, once Bothwire has your settings.

The split between the script panel's panes is not carried over; it goes back to its default.
