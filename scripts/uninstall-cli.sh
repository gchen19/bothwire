#!/bin/bash
# Uninstall the bothwire CLI binary, shell completions, and man page.
#
# Usage:
#   ./scripts/uninstall-cli.sh [--prefix /usr/local]
#
# NOTE: Does NOT remove the settings (user data); it prints where they are.
#
# Set BASH_/ZSH_/FISH_COMPLETION_DIR if you did when installing.

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
MAN_DIR="${MAN_DIR:-$PREFIX/share/man/man1}"

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; INSTALL_DIR="$PREFIX/bin"; MAN_DIR="$PREFIX/share/man/man1"; shift 2 ;;
        --prefix=*) PREFIX="${1#*=}"; INSTALL_DIR="$PREFIX/bin"; MAN_DIR="$PREFIX/share/man/man1"; shift ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

# Where the programs keep their settings (`src/config_dir.rs`).
if [ -n "${BOTHWIRE_CONFIG_DIR:-}" ]; then
    CONFIG_DIR="$BOTHWIRE_CONFIG_DIR"
elif [ "$(uname)" = Darwin ]; then
    CONFIG_DIR="$HOME/Library/Application Support/bothwire"
else
    CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/bothwire"
fi

echo "==> Bothwire CLI Uninstaller"
echo ""

remove_file() {
    local path="$1"
    if [ -f "$path" ]; then
        # -f: without it, rm asks about a file that root installed.
        rm -f "$path" 2>/dev/null || sudo rm -f "$path"
        echo "  Removed: $path"
    fi
}

# Binary
remove_file "$INSTALL_DIR/bothwire"

# Shell completions
if [ -n "${BASH_COMPLETION_DIR:-}" ]; then
    remove_file "$BASH_COMPLETION_DIR/bothwire"
else
    remove_file "$PREFIX/etc/bash_completion.d/bothwire"
    remove_file "/etc/bash_completion.d/bothwire"
fi
if [ -n "${ZSH_COMPLETION_DIR:-}" ]; then
    remove_file "$ZSH_COMPLETION_DIR/_bothwire"
else
    remove_file "$PREFIX/share/zsh/site-functions/_bothwire"
    remove_file "/usr/local/share/zsh/site-functions/_bothwire"
fi
if [ -n "${FISH_COMPLETION_DIR:-}" ]; then
    remove_file "$FISH_COMPLETION_DIR/bothwire.fish"
else
    remove_file "$HOME/.config/fish/completions/bothwire.fish"
    remove_file "$PREFIX/share/fish/vendor_completions.d/bothwire.fish"
fi

# Man page
remove_file "$MAN_DIR/bothwire.1"

echo ""
echo "==> Uninstall complete."
if [ -d "$CONFIG_DIR" ]; then
    echo "  Note: your settings were kept in $CONFIG_DIR"
    printf '  To remove them: rm -rf %q\n' "$CONFIG_DIR"
fi
