#!/bin/bash
# What an install from before the rename left behind: Bothwire was called Binate
# until gh #368. install-cli.sh and install-mcp.sh source this.
#
# It only looks, and prints the commands that remove what it finds. It never
# removes anything: the old programs may still be in use.
#
# Environment variables:
#   OLD_PREFIXES  — prefixes to look in, separated by colons
#                   (default: $PREFIX, /usr/local and ~/.local)

OLD_FOUND=""

old_prefixes() {
    tr ':' '\n' <<< "${OLD_PREFIXES:-$PREFIX:/usr/local:$HOME/.local}"
}

# Print the command given, under a heading the first time.
old_found() {
    if [ -z "$OLD_FOUND" ]; then
        echo ""
        echo "Bothwire was called Binate, and this is left of an older install."
        echo "Nothing was removed. When you no longer need it, run:"
    fi
    case "$OLD_FOUND" in *"|$1|"*) return 0 ;; esac
    OLD_FOUND="$OLD_FOUND|$1|"
    echo "    $1"
}

old_file() {
    local rm="rm"
    [ -e "$1" ] || [ -L "$1" ] || return 0
    [ -w "$(dirname "$1")" ] || rm="sudo rm"
    old_found "$rm $(printf '%q' "$1")"
}

# The CLI, its completions and its man page. Uses install-cli.sh's variables.
print_old_cli() {
    local p
    old_file "$INSTALL_DIR/binate"
    old_file "$MAN_DIR/binate.1"
    [ -z "${BASH_COMPLETION_DIR:-}" ] || old_file "$BASH_COMPLETION_DIR/binate"
    [ -z "${ZSH_COMPLETION_DIR:-}" ] || old_file "$ZSH_COMPLETION_DIR/_binate"
    [ -z "${FISH_COMPLETION_DIR:-}" ] || old_file "$FISH_COMPLETION_DIR/binate.fish"
    while IFS= read -r p; do
        old_file "$p/bin/binate"
        old_file "$p/share/man/man1/binate.1"
        old_file "$p/etc/bash_completion.d/binate"
        old_file "$p/share/zsh/site-functions/_binate"
        old_file "$p/share/fish/vendor_completions.d/binate.fish"
    done < <(old_prefixes)
    # Outside every prefix, so the tests, which set OLD_PREFIXES, leave it out:
    # a machine they run on may have one.
    [ -n "${OLD_PREFIXES:-}" ] || old_file "/etc/bash_completion.d/binate"
    old_file "$HOME/.config/fish/completions/binate.fish"
}

# The MCP server and, unless REGISTER=0, its entry in Claude Code.
print_old_mcp() {
    local p
    old_file "$INSTALL_DIR/binate-mcp"
    while IFS= read -r p; do
        old_file "$p/bin/binate-mcp"
    done < <(old_prefixes)
    if [ "$REGISTER" = "1" ] && command -v claude >/dev/null 2>&1 &&
        claude mcp get binate >/dev/null 2>&1 </dev/null; then
        # Without -s it is removed from whichever scope has it.
        old_found "claude mcp remove binate"
        echo "  Permission rules for mcp__binate__* do not carry over; the tools are now mcp__bothwire__*,"
        echo "  and some have new names: docs/Upgrading.md has the list."
    fi
}
