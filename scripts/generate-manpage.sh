#!/bin/bash
# Generate a man page for the macterm CLI.
#
# Usage:
#   ./scripts/generate-manpage.sh [path-to-macterm-binary]
#
# If no binary path is given, looks in the default DerivedData location.
# Outputs roff man page to stdout.

set -euo pipefail

BINARY="${1:-}"

if [ -z "$BINARY" ]; then
    # Find the most recently built binary
    BINARY=$(find ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/*/macterm \
        -type f 2>/dev/null | head -1)
    if [ -z "$BINARY" ]; then
        echo "Error: macterm binary not found. Build it first:" >&2
        echo "  xcodebuild -scheme MacTermCLI -destination 'platform=macOS' build" >&2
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

name = data.get('commandName', 'macterm')
abstract = data.get('abstract', 'MacTerm CLI')

print('.TH MACTERM 1 \"$DATE\" \"$VERSION\" \"MacTerm CLI Manual\"')
print('.SH NAME')
print(f'{name} \\\\- {abstract}')
print('.SH SYNOPSIS')
print(f'.B {name}')
print('.IR command')
print('[options]')
print('.SH DESCRIPTION')
print(f'{abstract}.')
print('.PP')
print('The macterm CLI provides command-line control of serial ports, either by')
print('talking to the running MacTerm GUI app (via Unix domain sockets) or')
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
print('Override app socket path (default: /tmp/macterm-app.sock).')
print('.TP')
print('.B --version')
print('Show version.')
print('.TP')
print('.B -h, --help')
print('Show help information.')
print('.SH CONFIGURATION')
print('CLI configuration is stored in ~/.config/macterm/cli.json.')
print('Use \"macterm settings\" to manage configuration.')
print('.SH FILES')
print('.TP')
print('.I ~/.config/macterm/cli.json')
print('CLI configuration file.')
print('.TP')
print('.I /tmp/macterm-app.sock')
print('App control socket (created by the MacTerm GUI app).')
print('.TP')
print('.I /tmp/macterm-<session-id>.sock')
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
.TH MACTERM 1 "$DATE" "$VERSION" "MacTerm CLI Manual"
.SH NAME
macterm \- MacTerm CLI \(em control serial ports, sessions, and profiles
.SH SYNOPSIS
.B macterm
.IR command
[options]
.SH DESCRIPTION
The macterm CLI provides command-line control of serial ports, either by
talking to the running MacTerm GUI app (via Unix domain sockets) or
standalone in headless mode.
.SH COMMANDS
.TP
.B sessions
Manage GUI sessions (list, create, close, select).
.TP
.B ports
List available serial ports.
.TP
.B profiles
Manage connection profiles (list, connect, delete).
.TP
.B send
Send data to active session.
.TP
.B receive
Wait for pattern match or stream raw RX data.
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
Override app socket path (default: /tmp/macterm-app.sock).
.TP
.B --version
Show version.
.TP
.B -h, --help
Show help information.
.SH CONFIGURATION
CLI configuration is stored in ~/.config/macterm/cli.json.
Use "macterm settings" to manage configuration.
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
.I ~/.config/macterm/cli.json
CLI configuration file.
.TP
.I /tmp/macterm-app.sock
App control socket (created by the MacTerm GUI app).
.TP
.I /tmp/macterm-<session-id>.sock
Per-session socket for serial sessions.
.SH AUTHORS
George Chen
.SH SEE ALSO
.BR screen (1),
.BR minicom (1),
.BR picocom (1)
ROFF
