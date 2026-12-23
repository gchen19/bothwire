#!/bin/bash
# Uninstall the bothwire-mcp server binary and unregister it from Claude Code.
#
# Usage:
#   ./scripts/uninstall-mcp.sh [--prefix /usr/local]
#
# Environment variables:
#   PREFIX        — base prefix (default: /usr/local)
#   INSTALL_DIR   — binary install directory (default: $PREFIX/bin)
#   UNREGISTER    — set to 0 to leave the Claude Code registration in place
#   MCP_NAME      — Claude Code server name to remove (default: bothwire)

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
UNREGISTER="${UNREGISTER:-1}"
MCP_NAME="${MCP_NAME:-bothwire}"

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; INSTALL_DIR="$PREFIX/bin"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; INSTALL_DIR="$PREFIX/bin"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

echo "==> bothwire-mcp Uninstaller"
echo ""

DEST="$INSTALL_DIR/bothwire-mcp"
if [ -f "$DEST" ]; then
    # -f: without it, rm asks about a file that root installed, unseen.
    if rm -f "$DEST" 2>/dev/null; then
        echo "  Removed: $DEST"
    elif command -v sudo >/dev/null 2>&1; then
        sudo rm -f "$DEST"
        echo "  Removed: $DEST"
    else
        echo "  Could not remove $DEST (permission denied, no sudo)." >&2
    fi
else
    echo "  Not installed: $DEST"
fi

if [ "$UNREGISTER" = "1" ] && command -v claude >/dev/null 2>&1; then
    if claude mcp remove "$MCP_NAME" -s user >/dev/null 2>&1; then
        echo "  Unregistered Claude Code server '$MCP_NAME' (user scope)"
    fi
fi

echo ""
echo "==> Uninstall complete."
