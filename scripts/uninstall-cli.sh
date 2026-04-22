#!/bin/bash
# Uninstall the binate CLI binary, shell completions, and man page.
#
# Usage:
#   ./scripts/uninstall-cli.sh [--prefix /usr/local]
#
# NOTE: Does NOT remove ~/.config/binate/ (user data).

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
MAN_DIR="${MAN_DIR:-$PREFIX/share/man/man1}"

echo "==> Binate CLI Uninstaller"
echo ""

remove_file() {
    local path="$1"
    if [ -f "$path" ]; then
        rm "$path"
        echo "  Removed: $path"
    fi
}

# Binary
remove_file "$INSTALL_DIR/binate"

# Shell completions
remove_file "$PREFIX/etc/bash_completion.d/binate"
remove_file "/etc/bash_completion.d/binate"
remove_file "$PREFIX/share/zsh/site-functions/_binate"
remove_file "/usr/local/share/zsh/site-functions/_binate"
remove_file "$HOME/.config/fish/completions/binate.fish"
remove_file "$PREFIX/share/fish/vendor_completions.d/binate.fish"

# Man page
remove_file "$MAN_DIR/binate.1"

echo ""
echo "==> Uninstall complete."
echo "  Note: ~/.config/binate/ was preserved (user data)."
echo "  To remove it: rm -rf ~/.config/binate"
