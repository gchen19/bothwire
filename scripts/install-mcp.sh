#!/bin/bash
# Install the bothwire-mcp server binary to a stable location and (re)register it
# with Claude Code, so the MCP no longer breaks when the Cargo `target/` dir is
# cleaned.
#
# Why this exists: the MCP was registered with an absolute path into
# `bothwire-ui/src-tauri/target/release/bothwire-mcp`. A `cargo clean` / target wipe
# deletes that file, and Claude Code then reports `bothwire ✘ Failed to connect`
# — the agent gets zero `mcp__bothwire__*` tools. Installing to $PREFIX/bin gives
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
#   MCP_NAME      — Claude Code server name to register (default: bothwire)

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
SKIP_BUILD="${SKIP_BUILD:-0}"
REGISTER="${REGISTER:-1}"
MCP_NAME="${MCP_NAME:-bothwire}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TAURI_DIR="$PROJECT_DIR/bothwire-ui/src-tauri"
# shellcheck source=scripts/find-old-install.sh
. "$SCRIPT_DIR/find-old-install.sh"

# Allow `--prefix /path` as an alternative to the PREFIX env var.
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; INSTALL_DIR="$PREFIX/bin"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; INSTALL_DIR="$PREFIX/bin"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

echo "==> bothwire-mcp Installer"
echo ""

# 1. Build
if [ "$SKIP_BUILD" != "1" ]; then
    echo "Building bothwire-mcp (Release)..."
    ( cd "$TAURI_DIR" && cargo build --release --bin bothwire-mcp 2>&1 | tail -3 )
    echo "Build complete."
fi

# Cargo builds elsewhere when CARGO_TARGET_DIR is set; a relative one starts where
# cargo ran.
TARGET_DIR="$(cd "$TAURI_DIR" && cd "${CARGO_TARGET_DIR:-target}" 2>/dev/null && pwd)" ||
    TARGET_DIR="$TAURI_DIR/target"
BINARY="$TARGET_DIR/release/bothwire-mcp"
if [ ! -f "$BINARY" ]; then
    echo "Error: bothwire-mcp not found at $BINARY" >&2
    echo "       Build it first (omit SKIP_BUILD) or run:" >&2
    echo "       cd $TAURI_DIR && cargo build --release --bin bothwire-mcp" >&2
    exit 1
fi

# 2. Install binary to the stable path.
#    Remove the destination first so the copy lands on a FRESH inode: on
#    macOS (Apple Silicon), overwriting a signed binary in place leaves the
#    kernel's code-signature cache stale and every subsequent exec is killed
#    with SIGKILL — Claude Code then shows "✘ Failed to connect" with zero
#    tools, the exact failure this installer exists to prevent (gh #163).
DEST="$INSTALL_DIR/bothwire-mcp"
echo ""
echo "Installing binary to $DEST..."
# The destination may be root-owned (e.g. /usr/local/bin); fall back to sudo.
# `mkdir -p` belongs INSIDE this chain, not before it: a prefix whose bin/ does
# not exist yet and is not user-creatable (a fresh /usr/local/bin) would
# otherwise die on a bare `mkdir: Permission denied` under `set -e`, never
# reaching either the sudo fallback or the friendly message below. install-cli.sh
# has always had it this way round (gh #210).
if mkdir -p "$INSTALL_DIR" 2>/dev/null && rm -f "$DEST" 2>/dev/null && cp "$BINARY" "$DEST" 2>/dev/null; then
    chmod 755 "$DEST"
elif command -v sudo >/dev/null 2>&1; then
    echo "  (need elevated permissions to write $INSTALL_DIR)"
    sudo mkdir -p "$INSTALL_DIR"
    sudo rm -f "$DEST"
    sudo cp "$BINARY" "$DEST"
    sudo chmod 755 "$DEST"
else
    echo "Error: cannot write $DEST and sudo is unavailable." >&2
    echo "       Re-run with a writable --prefix, e.g. --prefix \"\$HOME/.local\"." >&2
    exit 1
fi
echo "  Installed: $DEST"

# 2b. Smoke-check: the installed copy must actually execute. Exit >= 126
#     means it couldn't run at all (e.g. 137 = SIGKILL from the stale
#     code-signature cache above). `--version` answers without starting the
#     server, which would import old settings during an install (gh #368).
RC=0
"$DEST" --version >/dev/null 2>&1 || RC=$?
if [ "$RC" -ge 126 ]; then
    echo "Error: installed binary at $DEST does not execute (exit $RC)." >&2
    echo "       On macOS this usually means a stale code-signature; try" >&2
    echo "       removing the file and re-running this installer." >&2
    exit 1
fi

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
echo "The Bothwire app does not have to be running: without it, the tools open ports"
echo "with the bothwire command, so install that too (scripts/install-cli.sh)."
echo "Restart Claude Code to pick up the tools, then confirm with:  claude mcp list"

print_old_mcp
