#!/bin/bash
# Install the bothwire CLI binary, shell completions, and man page.
#
# Installs the **Rust** CLI (bothwire-ui/src-tauri/src/bin/bothwire.rs) — the
# actively-developed binary that carries the Tauri product's feature set
# (modbus, self-registering `direct` sessions per gh #172, etc.) and the one
# `bothwire-mcp` shells out to. The old Swift `BinateCLI` is frozen under
# legacy/swift/ (gh #307) and is not built or installed.
#
# Usage:
#   ./scripts/install-cli.sh [--prefix /usr/local]
#
# Environment variables:
#   INSTALL_DIR   — binary install directory (default: $PREFIX/bin)
#   MAN_DIR       — man page directory (default: $PREFIX/share/man/man1)
#   PREFIX        — base prefix (default: /usr/local)
#   SKIP_BUILD    — set to 1 to skip building (use the existing target/ binary)

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
MAN_DIR="${MAN_DIR:-$PREFIX/share/man/man1}"
SKIP_BUILD="${SKIP_BUILD:-0}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TAURI_DIR="$PROJECT_DIR/bothwire-ui/src-tauri"
# shellcheck source=scripts/find-old-install.sh
. "$SCRIPT_DIR/find-old-install.sh"
# Where the programs keep their settings (`dirs::config_dir` in Rust).
if [ "$(uname)" = Darwin ]; then
    CONFIG_DIR="$HOME/Library/Application Support/bothwire"
else
    CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/bothwire"
fi

# Allow `--prefix /path` as an alternative to the PREFIX env var.
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; INSTALL_DIR="$PREFIX/bin"; MAN_DIR="$PREFIX/share/man/man1"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; INSTALL_DIR="$PREFIX/bin"; MAN_DIR="$PREFIX/share/man/man1"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

echo "==> Bothwire CLI Installer (Rust)"
echo ""

# Copy $1 -> $2 with mode $3 (default 644), creating the parent dir. Falls back
# to sudo when the destination tree is not user-writable (e.g. /usr/local).
# Removes the destination first so the copy lands on a FRESH inode: on macOS,
# overwriting a binary in place can leave the kernel's code-signature cache
# stale and SIGKILL the next exec (see gh #173 / install-mcp.sh).
install_file() {
    local src="$1" dst="$2" mode="${3:-644}" dir
    dir="$(dirname "$dst")"
    if mkdir -p "$dir" 2>/dev/null && rm -f "$dst" 2>/dev/null && cp "$src" "$dst" 2>/dev/null; then
        chmod "$mode" "$dst"
    elif command -v sudo >/dev/null 2>&1; then
        echo "  (need elevated permissions to write $dir)"
        sudo mkdir -p "$dir"
        sudo rm -f "$dst"
        sudo cp "$src" "$dst"
        sudo chmod "$mode" "$dst"
    else
        echo "Error: cannot write $dst and sudo is unavailable." >&2
        echo "       Re-run with a writable --prefix, e.g. --prefix \"\$HOME/.local\"." >&2
        return 1
    fi
}

# 1. Build
if [ "$SKIP_BUILD" != "1" ]; then
    echo "Building bothwire CLI (Release)..."
    ( cd "$TAURI_DIR" && cargo build --release --bin bothwire 2>&1 | tail -3 )
    echo "Build complete."
fi

# Cargo builds elsewhere when CARGO_TARGET_DIR is set; a relative one starts where
# cargo ran.
TARGET_DIR="$(cd "$TAURI_DIR" && cd "${CARGO_TARGET_DIR:-target}" 2>/dev/null && pwd)" ||
    TARGET_DIR="$TAURI_DIR/target"
BINARY="$TARGET_DIR/release/bothwire"
if [ ! -f "$BINARY" ]; then
    echo "Error: bothwire not found at $BINARY" >&2
    echo "       Build it first (omit SKIP_BUILD) or run:" >&2
    echo "       cd $TAURI_DIR && cargo build --release --bin bothwire" >&2
    exit 1
fi

# 2. Install binary (must succeed).
DEST="$INSTALL_DIR/bothwire"
echo ""
echo "Installing binary to $DEST..."
install_file "$BINARY" "$DEST" 755
echo "  Installed: $DEST"

# 2b. Smoke-check: the installed copy must actually execute. Exit >= 126 means
#     it couldn't run at all (e.g. 137 = SIGKILL from the stale code-signature
#     cache above); a healthy binary prints its version and exits 0.
RC=0
"$DEST" --version >/dev/null 2>&1 || RC=$?
if [ "$RC" -ge 126 ]; then
    echo "Error: installed binary at $DEST does not execute (exit $RC)." >&2
    echo "       On macOS this usually means a stale code-signature; remove the" >&2
    echo "       file and re-run this installer." >&2
    exit 1
fi

# Temp files for generated completions / man page (cleaned on exit).
TMP_COMP="$(mktemp)"
TMP_MAN="$(mktemp)"
trap 'rm -f "$TMP_COMP" "$TMP_MAN"' EXIT

# 3. Shell completions (best-effort). The Rust CLI emits them via
#    `bothwire completions <shell>`.
echo "Installing shell completions..."

BASH_COMP_DIR="${BASH_COMPLETION_DIR:-}"
if [ -z "$BASH_COMP_DIR" ]; then
    if [ -d "$PREFIX/etc/bash_completion.d" ]; then BASH_COMP_DIR="$PREFIX/etc/bash_completion.d"
    elif [ -d "/etc/bash_completion.d" ]; then BASH_COMP_DIR="/etc/bash_completion.d"; fi
fi
if [ -n "$BASH_COMP_DIR" ] && "$DEST" completions bash > "$TMP_COMP" 2>/dev/null; then
    install_file "$TMP_COMP" "$BASH_COMP_DIR/bothwire" 644 && echo "  bash: $BASH_COMP_DIR/bothwire" || true
fi

ZSH_COMP_DIR="${ZSH_COMPLETION_DIR:-}"
if [ -z "$ZSH_COMP_DIR" ]; then
    if [ -d "$PREFIX/share/zsh/site-functions" ]; then ZSH_COMP_DIR="$PREFIX/share/zsh/site-functions"
    elif [ -d "/usr/local/share/zsh/site-functions" ]; then ZSH_COMP_DIR="/usr/local/share/zsh/site-functions"; fi
fi
if [ -n "$ZSH_COMP_DIR" ] && "$DEST" completions zsh > "$TMP_COMP" 2>/dev/null; then
    install_file "$TMP_COMP" "$ZSH_COMP_DIR/_bothwire" 644 && echo "  zsh:  $ZSH_COMP_DIR/_bothwire" || true
fi

FISH_COMP_DIR="${FISH_COMPLETION_DIR:-}"
if [ -z "$FISH_COMP_DIR" ]; then
    if [ -d "$HOME/.config/fish/completions" ]; then FISH_COMP_DIR="$HOME/.config/fish/completions"
    elif [ -d "$PREFIX/share/fish/vendor_completions.d" ]; then FISH_COMP_DIR="$PREFIX/share/fish/vendor_completions.d"; fi
fi
if [ -n "$FISH_COMP_DIR" ] && "$DEST" completions fish > "$TMP_COMP" 2>/dev/null; then
    install_file "$TMP_COMP" "$FISH_COMP_DIR/bothwire.fish" 644 && echo "  fish: $FISH_COMP_DIR/bothwire.fish" || true
fi

# 4. Man page (best-effort): prefer the checked-in page, else generate one.
echo "Installing man page..."
if [ -f "$PROJECT_DIR/docs/bothwire.1" ]; then
    cp "$PROJECT_DIR/docs/bothwire.1" "$TMP_MAN"
    install_file "$TMP_MAN" "$MAN_DIR/bothwire.1" 644 && echo "  man:  $MAN_DIR/bothwire.1" || true
elif "$SCRIPT_DIR/generate-manpage.sh" "$DEST" > "$TMP_MAN" 2>/dev/null && [ -s "$TMP_MAN" ]; then
    install_file "$TMP_MAN" "$MAN_DIR/bothwire.1" 644 && echo "  man:  $MAN_DIR/bothwire.1 (generated)" || true
fi

# 5. Summary
echo ""
echo "==> Installation complete!"
echo ""
echo "  Binary:      $DEST"
echo "  Man page:    $MAN_DIR/bothwire.1"
echo "  Config:      $CONFIG_DIR/cli.json"
echo ""
"$DEST" --version
echo "Run 'bothwire --help' to get started."
echo "Run 'man bothwire' to view the manual."

print_old_cli
