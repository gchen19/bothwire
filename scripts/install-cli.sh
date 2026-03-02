#!/bin/bash
# Install the macterm CLI binary, shell completions, and man page.
#
# Usage:
#   ./scripts/install-cli.sh [--prefix /usr/local]
#
# Environment variables:
#   INSTALL_DIR   — binary install directory (default: $PREFIX/bin)
#   MAN_DIR       — man page directory (default: $PREFIX/share/man/man1)
#   PREFIX        — base prefix (default: /usr/local)
#   SKIP_BUILD    — set to 1 to skip building (use existing binary)

set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
INSTALL_DIR="${INSTALL_DIR:-$PREFIX/bin}"
MAN_DIR="${MAN_DIR:-$PREFIX/share/man/man1}"
SKIP_BUILD="${SKIP_BUILD:-0}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "==> MacTerm CLI Installer"
echo ""

# 1. Build
if [ "$SKIP_BUILD" != "1" ]; then
    echo "Building MacTermCLI (Release)..."
    cd "$PROJECT_DIR"
    xcodegen generate 2>/dev/null || true
    xcodebuild -project MacTerm.xcodeproj \
        -scheme MacTermCLI \
        -configuration Release \
        -destination 'platform=macOS' \
        build \
        -quiet 2>&1 | tail -5
    echo "Build complete."
fi

# Find the built binary
BINARY=$(find ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Release/macterm \
    -type f 2>/dev/null | head -1)

if [ -z "$BINARY" ]; then
    # Fall back to Debug
    BINARY=$(find ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Debug/macterm \
        -type f 2>/dev/null | head -1)
fi

if [ -z "$BINARY" ]; then
    echo "Error: macterm binary not found in DerivedData." >&2
    exit 1
fi

# 2. Install binary
echo ""
echo "Installing binary to $INSTALL_DIR/macterm..."
mkdir -p "$INSTALL_DIR"
cp "$BINARY" "$INSTALL_DIR/macterm"
chmod 755 "$INSTALL_DIR/macterm"

# 3. Install shell completions
echo "Installing shell completions..."

# Bash
BASH_COMP_DIR="${BASH_COMPLETION_DIR:-}"
if [ -z "$BASH_COMP_DIR" ]; then
    if [ -d "$PREFIX/etc/bash_completion.d" ]; then
        BASH_COMP_DIR="$PREFIX/etc/bash_completion.d"
    elif [ -d "/etc/bash_completion.d" ]; then
        BASH_COMP_DIR="/etc/bash_completion.d"
    fi
fi
if [ -n "$BASH_COMP_DIR" ]; then
    mkdir -p "$BASH_COMP_DIR"
    "$INSTALL_DIR/macterm" --generate-completion-script bash > "$BASH_COMP_DIR/macterm" 2>/dev/null || true
    echo "  bash: $BASH_COMP_DIR/macterm"
fi

# Zsh
ZSH_COMP_DIR="${ZSH_COMPLETION_DIR:-}"
if [ -z "$ZSH_COMP_DIR" ]; then
    if [ -d "$PREFIX/share/zsh/site-functions" ]; then
        ZSH_COMP_DIR="$PREFIX/share/zsh/site-functions"
    elif [ -d "/usr/local/share/zsh/site-functions" ]; then
        ZSH_COMP_DIR="/usr/local/share/zsh/site-functions"
    fi
fi
if [ -n "$ZSH_COMP_DIR" ]; then
    mkdir -p "$ZSH_COMP_DIR"
    "$INSTALL_DIR/macterm" --generate-completion-script zsh > "$ZSH_COMP_DIR/_macterm" 2>/dev/null || true
    echo "  zsh:  $ZSH_COMP_DIR/_macterm"
fi

# Fish
FISH_COMP_DIR="${FISH_COMPLETION_DIR:-}"
if [ -z "$FISH_COMP_DIR" ]; then
    if [ -d "$HOME/.config/fish/completions" ]; then
        FISH_COMP_DIR="$HOME/.config/fish/completions"
    elif [ -d "$PREFIX/share/fish/vendor_completions.d" ]; then
        FISH_COMP_DIR="$PREFIX/share/fish/vendor_completions.d"
    fi
fi
if [ -n "$FISH_COMP_DIR" ]; then
    mkdir -p "$FISH_COMP_DIR"
    "$INSTALL_DIR/macterm" --generate-completion-script fish > "$FISH_COMP_DIR/macterm.fish" 2>/dev/null || true
    echo "  fish: $FISH_COMP_DIR/macterm.fish"
fi

# 4. Install man page
echo "Installing man page..."
mkdir -p "$MAN_DIR"
if [ -f "$PROJECT_DIR/docs/macterm.1" ]; then
    cp "$PROJECT_DIR/docs/macterm.1" "$MAN_DIR/macterm.1"
    echo "  man:  $MAN_DIR/macterm.1"
else
    # Generate from binary
    "$SCRIPT_DIR/generate-manpage.sh" "$INSTALL_DIR/macterm" > "$MAN_DIR/macterm.1" 2>/dev/null || true
    echo "  man:  $MAN_DIR/macterm.1 (generated)"
fi

# 5. Summary
echo ""
echo "==> Installation complete!"
echo ""
echo "  Binary:      $INSTALL_DIR/macterm"
echo "  Man page:    $MAN_DIR/macterm.1"
echo "  Config:      ~/.config/macterm/cli.json"
echo ""
echo "Run 'macterm --help' to get started."
echo "Run 'man macterm' to view the manual."
