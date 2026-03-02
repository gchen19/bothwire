#!/bin/bash
# Uninstall the macterm CLI binary, shell completions, and man page.
#
# Usage:
#   ./scripts/uninstall-cli.sh [--prefix /usr/local]
#
# NOTE: Does NOT remove ~/.config/macterm/ (user data).

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
MAN_DIR="${MAN_DIR:-$PREFIX/share/man/man1}"

echo "==> MacTerm CLI Uninstaller"
echo ""

remove_file() {
    local path="$1"
    if [ -f "$path" ]; then
        rm "$path"
        echo "  Removed: $path"
    fi
}

# Binary
remove_file "$INSTALL_DIR/macterm"

# Shell completions
remove_file "$PREFIX/etc/bash_completion.d/macterm"
remove_file "/etc/bash_completion.d/macterm"
remove_file "$PREFIX/share/zsh/site-functions/_macterm"
remove_file "/usr/local/share/zsh/site-functions/_macterm"
remove_file "$HOME/.config/fish/completions/macterm.fish"
remove_file "$PREFIX/share/fish/vendor_completions.d/macterm.fish"

# Man page
remove_file "$MAN_DIR/macterm.1"

echo ""
echo "==> Uninstall complete."
echo "  Note: ~/.config/macterm/ was preserved (user data)."
echo "  To remove it: rm -rf ~/.config/macterm"
