# Upgrading from Binate

Bothwire was called Binate until version 0.1.0. This page is for people who built and used it under that name.

## Before you start Bothwire

Quit the Binate app and stop any `binate direct` session. Old and new builds do not see each other's sessions, and a port that one holds is busy for the other. If one is still running, the MCP tools `health` and `sessions_list` say so under `old_version`.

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

The copy is skipped when `BOTHWIRE_CONFIG_DIR`, `BOTHWIRE_SETTINGS_FILE`, `BOTHWIRE_MCP_REGISTRY` or `BOTHWIRE_SOCKET_DIR` is set, because tests and development builds use those to stay away from your files.

## What you need to change

- **Command line and MCP server.** Run `./scripts/install-cli.sh` and `./scripts/install-mcp.sh`. They print the commands that remove the old programs, completions, man page and Claude Code registration, and remove nothing themselves.
- **Claude Code permission rules** that name `mcp__binate__*`: the tools are now `mcp__bothwire__*`, and some have [new names](#mcp-tool-names). Other MCP clients need the new server name and path in their config.
- **Python scripts**: `from binate import Binate` is now `from bothwire import Bothwire`. Reinstall the package with `pip install -e python`.
- **Shell scripts**: `binate` is now `bothwire`, `BINATE_*` variables are `BOTHWIRE_*`, and sockets are `/tmp/bothwire-*.sock`. The old names are not accepted.
- **The old app**: delete `Binate.app`, or uninstall Binate, once Bothwire has your settings.

## MCP tool names

The MCP server now offers four tools by default, and all 30 with `BOTHWIRE_MCP_TOOLS=full`: see [Which tools are offered](MCP-Server.md#which-tools-are-offered). The old names are not accepted, neither from Binate nor from builds of Bothwire before 0.1.0. Change them in permission rules, prompts and notes for agents.

| Old tool | New tool | Tier |
|---|---|---|
| `serial_connect`, `direct_connect` | `serial_open` | `basic` |
| `serial_probe` | `serial_open`, then `serial_command` to send or `serial_read` to listen | `basic` |
| `serial_receive` | `serial_read` | `basic` |
| `session_disconnect`, `direct_disconnect` | `serial_close` | `basic` |
| `ports_list` | `serial_open` without a port, or `ports_list` | `basic`, or `full` |
| `app_status` | `health` | `full` |
| `sessions_discover` | `sessions_list` | `full` |

Some arguments changed too:

| Old | New |
|---|---|
| `serial_probe`: `send` | `serial_command`: `command` |
| `serial_probe`: `wait_for` | `serial_command`: `expect` |
| `serial_probe`: `hex` | `\xNN` in `command` for each byte |
| `serial_probe`: `read_ms` | `serial_read`: `listen_sec`, in seconds |
| `serial_probe`: `keep_open` | gone: a port stays open until `serial_close` |
| `sessions_list`: `id` in the answer | `session_id` |

`serial_command` adds `\r` to what it sends; pass `ending: ""` for nothing. The four `basic` tools refuse arguments that they do not have.

The other tools keep their names and need `full`: `serial_send`, `session_info`, `session_select`, `sessions_list`, `modem_status`, `modem_set`, `send_break`, `hex_dump`, `hex_clear`, `health`, `decoder_*`, `follow_*` and `router_*`.

In Claude Code, a rule `mcp__binate__serial_receive` becomes `mcp__bothwire__serial_read`. The values `core` and `min` of `BOTHWIRE_MCP_TOOLS` are gone; both now give `basic`, with a warning.

## What is not carried over

The split between the script panel's panes goes back to its default.
