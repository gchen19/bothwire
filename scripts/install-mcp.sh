#!/bin/bash
# Install the binate-mcp server binary to a stable location and (re)register it
# with Claude Code, so the MCP no longer breaks when the Cargo `target/` dir is
# cleaned.
#
# Why this exists: the MCP was registered with an absolute path into
# `binate-ui/src-tauri/target/release/binate-mcp`. A `cargo clean` / target wipe
# deletes that file, and Claude Code then reports `binate ✘ Failed to connect`
# — the agent gets zero `mcp__binate__*` tools. Installing to $PREFIX/bin gives
# the config a path that survives rebuilds. See gh #163.
#
# Usage:
#   ./scripts/install-mcp.sh [--prefix /usr/local]
#
# Environment variables:
#   PREFIX        — base prefix (default: /usr/local)
#   INSTALL_DIR   — binary install directory (default: $PREFIX/bin)
#   SKIP_BUILD    — set to 1 to skip building (use existing target/ binary)
#   REGISTER      — set to 0 to skip (re)registering with the `claude` CLI
#   MCP_NAME      — Claude Code server name to register (default: binate)

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
SKIP_BUILD="${SKIP_BUILD:-0}"
REGISTER="${REGISTER:-1}"
MCP_NAME="${MCP_NAME:-binate}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TAURI_DIR="$PROJECT_DIR/binate-ui/src-tauri"

# Allow `--prefix /path` as an alternative to the PREFIX env var.
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; INSTALL_DIR="$PREFIX/bin"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; INSTALL_DIR="$PREFIX/bin"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

echo "==> binate-mcp Installer"
echo ""

# 1. Build
if [ "$SKIP_BUILD" != "1" ]; then
    echo "Building binate-mcp (Release)..."
    ( cd "$TAURI_DIR" && cargo build --release --bin binate-mcp 2>&1 | tail -3 )
    echo "Build complete."
fi

BINARY="$TAURI_DIR/target/release/binate-mcp"
if [ ! -f "$BINARY" ]; then
    echo "Error: binate-mcp not found at $BINARY" >&2
    echo "       Build it first (omit SKIP_BUILD) or run:" >&2
    echo "       cd $TAURI_DIR && cargo build --release --bin binate-mcp" >&2
    exit 1
fi

# 2. Install binary to the stable path.
DEST="$INSTALL_DIR/binate-mcp"
echo ""
echo "Installing binary to $DEST..."
mkdir -p "$INSTALL_DIR"
# The destination may be root-owned (e.g. /usr/local/bin); fall back to sudo.
if cp "$BINARY" "$DEST" 2>/dev/null; then
    chmod 755 "$DEST"
elif command -v sudo >/dev/null 2>&1; then
    echo "  (need elevated permissions to write $INSTALL_DIR)"
    sudo cp "$BINARY" "$DEST"
    sudo chmod 755 "$DEST"
else
    echo "Error: cannot write $DEST and sudo is unavailable." >&2
    echo "       Re-run with a writable --prefix, e.g. --prefix \"\$HOME/.local\"." >&2
    exit 1
fi
echo "  Installed: $DEST"

# 3. (Re)register with Claude Code at User scope, pointing at the stable path.
#    Best-effort: skipped cleanly if the `claude` CLI isn't on PATH.
if [ "$REGISTER" = "1" ]; then
    echo ""
    if command -v claude >/dev/null 2>&1; then
        echo "Registering '$MCP_NAME' with Claude Code (user scope) -> $DEST"
        # Remove any existing entry (points at the volatile target/ path) so the
        # add below repoints it. Both calls are best-effort and idempotent.
        claude mcp remove "$MCP_NAME" -s user >/dev/null 2>&1 || true
        if claude mcp add "$MCP_NAME" -s user -- "$DEST" >/dev/null 2>&1; then
            echo "  Registered. Verify with: claude mcp list"
        else
            echo "  Could not auto-register; register manually with:"
            echo "    claude mcp add $MCP_NAME -s user -- $DEST"
        fi
    else
        echo "The 'claude' CLI was not found on PATH; skipping auto-registration."
        echo "Register manually with:"
        echo "    claude mcp add $MCP_NAME -s user -- $DEST"
    fi
fi

# 4. Summary
echo ""
echo "==> Installation complete!"
echo ""
echo "  Binary:  $DEST"
echo "  Config:  Claude Code MCP server '$MCP_NAME' (user scope)"
echo ""
echo "The Binate app (or a 'binate direct' headless session) must be running"
echo "for the serial tools to have something to talk to. Restart Claude Code to"
echo "pick up the tools, then confirm with:  claude mcp list"
