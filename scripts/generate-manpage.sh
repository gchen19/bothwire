#!/bin/bash
# Generate a man page for the bothwire CLI.
#
# Usage:
#   ./scripts/generate-manpage.sh [path-to-bothwire-binary]
#
# If no binary path is given, uses the Rust CLI's release build
# (bothwire-ui/src-tauri/target/release/bothwire).
# Outputs roff man page to stdout.

set -euo pipefail

BINARY="${1:-}"

if [ -z "$BINARY" ]; then
    BINARY="$(cd "$(dirname "$0")/.." && pwd)/bothwire-ui/src-tauri/target/release/bothwire"
    if [ ! -e "$BINARY" ]; then
        echo "Error: bothwire binary not found. Build it first:" >&2
        echo "  (cd bothwire-ui/src-tauri && cargo build --release --bin bothwire)" >&2
        exit 1
    fi
fi

if [ ! -x "$BINARY" ]; then
    echo "Error: $BINARY is not executable" >&2
    exit 1
fi

DATE=$(date +"%B %d, %Y")
VERSION=$("$BINARY" --version 2>/dev/null || echo "0.1.0")

# Try ArgumentParser's experimental dump-help first
if HELP_JSON=$("$BINARY" --experimental-dump-help 2>/dev/null); then
    # Parse JSON with python3 to generate roff
    python3 -c "
import json, sys, textwrap

data = json.loads('''$HELP_JSON''')

name = data.get('commandName', 'bothwire')
abstract = data.get('abstract', 'Bothwire CLI')

print('.TH BOTHWIRE 1 \"$DATE\" \"$VERSION\" \"Bothwire CLI Manual\"')
print('.SH NAME')
print(f'{name} \\\\- {abstract}')
print('.SH SYNOPSIS')
print(f'.B {name}')
print('.IR command')
print('[options]')
print('.SH DESCRIPTION')
print(f'{abstract}.')
print('.PP')
print('The bothwire CLI provides command-line control of serial ports, either by')
print('talking to the running Bothwire GUI app (via Unix domain sockets) or')
print('standalone in headless mode.')
print('.SH COMMANDS')

subs = data.get('subcommands', [])
for sub in subs:
    sname = sub.get('commandName', '')
    sabstract = sub.get('abstract', '')
    print(f'.TP')
    print(f'.B {sname}')
    print(sabstract)

print('.SH GLOBAL OPTIONS')
print('.TP')
print('.B --session <id>')
print('Target a specific session by ID.')
print('.TP')
print('.B --json')
print('Machine-readable JSON output.')
print('.TP')
print('.B --app-socket <path>')
print('Override app socket path (default: /tmp/bothwire-app.sock).')
print('.TP')
print('.B --version')
print('Show version.')
print('.TP')
print('.B -h, --help')
print('Show help information.')
print('.SH CONFIGURATION')
print('CLI configuration is stored in ~/.config/bothwire/cli.json.')
print('Use \"bothwire settings\" to manage configuration.')
print('.SH FILES')
print('.TP')
print('.I ~/.config/bothwire/cli.json')
print('CLI configuration file.')
print('.TP')
print('.I /tmp/bothwire-app.sock')
print('App control socket (created by the Bothwire GUI app).')
print('.TP')
print('.I /tmp/bothwire-<session-id>.sock')
print('Per-session socket for serial sessions.')
print('.SH AUTHORS')
print('George Chen')
print('.SH SEE ALSO')
print('.BR screen (1),')
print('.BR minicom (1),')
print('.BR picocom (1)')
" 2>/dev/null && exit 0
fi

# Fallback: generate simplified man page from --help output
HELP=$("$BINARY" --help 2>&1 || true)

cat <<ROFF
.TH BOTHWIRE 1 "$DATE" "$VERSION" "Bothwire CLI Manual"
.SH NAME
bothwire \- Bothwire CLI \(em control serial ports, sessions, and profiles
.SH SYNOPSIS
.B bothwire
.IR command
[options]
.SH DESCRIPTION
The bothwire CLI provides command-line control of serial ports, either by
talking to the running Bothwire GUI app (via Unix domain sockets) or
standalone in headless mode.
.SH COMMANDS
.TP
.B sessions
List, create, close and select sessions. "sessions close" takes a port or a
session ID. It also stops a background session (bothwire direct) without the
app, and returns once the port is free.
.TP
.B ports
List available serial ports.
.TP
.B profiles
Manage connection profiles (list, connect, delete).
.TP
.B send
Send text to a session. Text goes out as UTF-8 and \\\\xNN as that one byte.
With --hex, send hex bytes ("48 45 4C").
.TP
.B receive
Wait for an answer (--wait-for, --wait-for-regex) or stream raw RX data. A wait
looks at what arrived since the last send, or at everything if nothing was sent
yet; with --whole-buffer it also finds older text.
.TP
.B buffer
Receive buffer operations (get, clear).
.TP
.B modem
Read/write modem signals (DTR/RTS/CTS/DSR/DCD).
.TP
.B break
Send break signal.
.TP
.B status
App status.
.TP
.B hex
Hex view data (dump, clear).
.TP
.B decoders
Protocol decoder control (list, enable, disable, messages).
.TP
.B follow
Stream live data (hex, decoder, rx).
.TP
.B log
Session logging (start, stop).
.TP
.B config
Serial port configuration (get, update).
.TP
.B info
Session info.
.TP
.B direct
Open a headless serial session (no GUI required).
.TP
.B settings
Manage CLI configuration (show, set, reset, path).
.SH GLOBAL OPTIONS
.TP
.B --session <id>
Target a specific session by ID.
.TP
.B --json
Machine-readable JSON output.
.TP
.B --app-socket <path>
Override app socket path (default: /tmp/bothwire-app.sock).
.TP
.B --version
Show version.
.TP
.B -h, --help
Show help information.
.SH CONFIGURATION
CLI configuration is stored in ~/.config/bothwire/cli.json.
Use "bothwire settings" to manage configuration.
.PP
Valid configuration keys:
.TP
.B default_session
Default session ID (overrides active session lookup).
.TP
.B output_format
Default output format: "text" or "json".
.TP
.B app_socket
Override app socket path.
.TP
.B default_baud
Default baud rate for headless mode.
.SH FILES
.TP
.I ~/.config/bothwire/cli.json
CLI configuration file.
.TP
.I /tmp/bothwire-app.sock
App control socket (created by the Bothwire GUI app).
.TP
.I /tmp/bothwire-<session-id>.sock
Per-session socket for serial sessions.
.SH AUTHORS
George Chen
.SH SEE ALSO
.BR screen (1),
.BR minicom (1),
.BR picocom (1)
ROFF
