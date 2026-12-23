#!/usr/bin/env bash
# Test harness for scripts/{install,uninstall}-{cli,mcp}.sh (gh #210).
#
# These two installers carry real logic that has broken before and would break
# silently again — the fresh-inode copy (gh #173), the sudo decision, the
# completions/man layout, and pointing Claude Code at a *stable* binary path
# rather than the volatile target/ one (gh #163). None of it is reachable from
# `cargo test`, because it is shell.
#
# The suite is hermetic and needs neither root nor a network:
#
#   * Each case builds a throwaway "project" — the real scripts/, the real
#     docs/bothwire.1, and a **stub** binary at the path the installer expects.
#     So it exercises the installer's own text without a 10-minute release
#     build, and without ever touching this checkout's target/ dir.
#   * A fake `sudo` and a fake `claude` sit first on PATH. The fake sudo makes
#     the escalation decision *observable* (and can never prompt for a
#     password, which would hang CI); the fake claude records the registration
#     arguments so we can assert what the MCP was pointed at.
#
# Usage:  ./scripts/test-install.sh [-v]

set -uo pipefail   # deliberately not -e: every case runs, then we report.

VERBOSE=0
[ "${1:-}" = "-v" ] && VERBOSE=1

REAL_SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REAL_PROJECT_DIR="$(cd "$REAL_SCRIPT_DIR/.." && pwd)"

PASSED=0
FAILED=0
CURRENT=""

# ── Reporting ────────────────────────────────────────────────────────────────

start() { CURRENT="$1"; [ "$VERBOSE" = 1 ] && echo "── $CURRENT"; return 0; }

ok()   { PASSED=$((PASSED + 1)); [ "$VERBOSE" = 1 ] && echo "   ok   $1"; return 0; }
bad()  { FAILED=$((FAILED + 1)); echo "   FAIL [$CURRENT] $1" >&2; return 0; }

check()      { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: expected '$3', got '$2'"; fi; }
check_file() { if [ -f "$2" ]; then ok "$1"; else bad "$1: no file at $2"; fi; }
check_exec() { if [ -x "$2" ]; then ok "$1"; else bad "$1: not executable: $2"; fi; }
check_grep() {  # name, pattern, file
    if [ -f "$3" ] && grep -q -- "$2" "$3"; then ok "$1"; else bad "$1: '$2' not found in $3"; fi
}
check_no_grep() {
    if [ ! -f "$3" ] || ! grep -q -- "$2" "$3"; then ok "$1"; else bad "$1: '$2' unexpectedly in $3"; fi
}
check_missing() { if [ ! -e "$2" ]; then ok "$1"; else bad "$1: $2 exists but should not"; fi; }

# macOS pads `wc` output with spaces, so compare a bare number (gh #382).
lines() { wc -l < "$1" | tr -d ' '; }

# ── Fixtures ─────────────────────────────────────────────────────────────────

# A throwaway project tree: the real installers, the real man page, and a stub
# release binary. $1 = "bothwire" | "bothwire-mcp"; $2 = stub exit code for the
# installer's post-install smoke check (default 0 / normal behaviour).
make_project() {
    local which_bin="$1" stub_rc="${2:-}" proj
    proj="$(mktemp -d)"
    mkdir -p "$proj/scripts" "$proj/docs" "$proj/bothwire-ui/src-tauri/target/release"
    cp "$REAL_SCRIPT_DIR"/install-cli.sh "$REAL_SCRIPT_DIR"/install-mcp.sh \
       "$REAL_SCRIPT_DIR"/uninstall-cli.sh "$REAL_SCRIPT_DIR"/uninstall-mcp.sh \
       "$REAL_SCRIPT_DIR"/find-old-install.sh "$REAL_SCRIPT_DIR"/generate-manpage.sh \
       "$proj/scripts/"
    chmod +x "$proj/scripts"/*.sh
    cp "$REAL_PROJECT_DIR/docs/bothwire.1" "$proj/docs/bothwire.1"

    local stub="$proj/bothwire-ui/src-tauri/target/release/$which_bin"
    if [ -n "$stub_rc" ]; then
        # A binary that cannot run — the gh #173 symptom (macOS SIGKILLs a
        # stale code signature with 137). The installer must catch this.
        printf '#!/usr/bin/env bash\nexit %s\n' "$stub_rc" > "$stub"
    else
        cat > "$stub" <<'STUB'
#!/usr/bin/env bash
case "${1:-}" in
    --version)    echo "bothwire 0.0.0-stub" ;;
    completions)  echo "# stub ${2:-} completions for bothwire" ;;
    *)            exit 1 ;;   # bothwire-mcp fed empty stdin exits non-zero too
esac
STUB
    fi
    chmod +x "$stub"
    echo "$proj"
}

# Fake `sudo` and `claude`, first on PATH for every case.
#
# The sudo shim never escalates — it records the attempt and fails. That makes
# "did the installer decide it needed sudo?" an assertion rather than a guess,
# and guarantees no case can block on a password prompt.
make_shims() {
    local shim="$1"
    mkdir -p "$shim"
    cat > "$shim/sudo" <<'SUDO'
#!/usr/bin/env bash
echo "$*" >> "$SUDO_LOG"
exit 1
SUDO
    cat > "$shim/claude" <<'CLAUDE'
#!/usr/bin/env bash
echo "$*" >> "$CLAUDE_LOG"
# As the real one: `mcp get` fails for a server that is not registered.
case "$*" in "mcp get "*) [ "${3:-}" = "${CLAUDE_HAS:-}" ] ;; esac
CLAUDE
    chmod +x "$shim/sudo" "$shim/claude"
}

WORK="$(mktemp -d)"
SHIM="$WORK/shim"
make_shims "$SHIM"
# Nothing here may read or change the files of the person running it.
export HOME="$WORK/home" OLD_PREFIXES="$WORK/no-old-install"
unset XDG_CONFIG_HOME CARGO_TARGET_DIR
mkdir -p "$HOME"
trap 'rm -rf "$WORK"' EXIT

# Run an installer with the shims in front of PATH and fresh logs.
# Sets: RC, SUDO_LOG, CLAUDE_LOG, OUT.
run_installer() {
    local script="$1"; shift
    SUDO_LOG="$WORK/sudo.log.$$-$RANDOM"; : > "$SUDO_LOG"
    CLAUDE_LOG="$WORK/claude.log.$$-$RANDOM"; : > "$CLAUDE_LOG"
    OUT="$WORK/out.log.$$-$RANDOM"
    export SUDO_LOG CLAUDE_LOG
    PATH="$SHIM:$PATH" SKIP_BUILD=1 "$script" "$@" > "$OUT" 2>&1
    RC=$?
    [ "$VERBOSE" = 1 ] && [ "$RC" != 0 ] && sed 's/^/      | /' "$OUT"
    return 0
}

# Where completions land, so a case doesn't depend on /etc/bash_completion.d
# happening to exist on the box.
comp_env() {
    local root="$1"
    export BASH_COMPLETION_DIR="$root/bash" \
           ZSH_COMPLETION_DIR="$root/zsh" \
           FISH_COMPLETION_DIR="$root/fish"
    mkdir -p "$BASH_COMPLETION_DIR" "$ZSH_COMPLETION_DIR" "$FISH_COMPLETION_DIR"
}

nlink() { stat -c %h "$1" 2>/dev/null || stat -f %l "$1" 2>/dev/null; }

# Did the installer *unlink* the destination before copying, or overwrite it in
# place? Comparing inode numbers can't answer this — ext4 hands the just-freed
# inode straight back, so a correct installer looks identical to a broken one.
#
# A hard link settles it. Link the installed file to a witness, re-install, then
# look at the witness: an unlink-then-copy leaves it holding the OLD bytes with
# a link count of 1, while an in-place overwrite writes through the link and the
# witness changes with it. That distinction is the whole of gh #173 — on macOS
# an in-place overwrite leaves the kernel's code-signature cache stale and
# SIGKILLs the next exec.
check_replaced_not_overwritten() {
    local dst="$1" witness="$2"
    if [ "$(cat "$witness" 2>/dev/null)" = "sentinel" ] && [ "$(nlink "$witness")" = "1" ]; then
        ok "destination was replaced, not overwritten in place"
    else
        bad "the installer wrote through a hard link to $dst — an in-place \
overwrite leaves macOS's code-signature cache stale and SIGKILLs the next exec"
    fi
}

# ── install-cli.sh ───────────────────────────────────────────────────────────

test_cli_installs_full_layout() {
    start "install-cli.sh --prefix produces binary + completions + man page"
    local proj prefix; proj="$(make_project bothwire)"; prefix="$WORK/cli-layout"
    comp_env "$WORK/cli-layout-comp"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"

    check      "exits 0"                "$RC" 0
    check_exec "binary is executable"   "$prefix/bin/bothwire"
    check_file "man page installed"     "$prefix/share/man/man1/bothwire.1"
    check_file "bash completions"       "$BASH_COMPLETION_DIR/bothwire"
    check_file "zsh completions"        "$ZSH_COMPLETION_DIR/_bothwire"
    check_file "fish completions"       "$FISH_COMPLETION_DIR/bothwire.fish"
    check_grep "completions came from the installed binary" "stub bash completions" \
               "$BASH_COMPLETION_DIR/bothwire"
    # A writable prefix must never escalate.
    check "no sudo for a writable prefix" "$(lines "$SUDO_LOG")" "0"
    rm -rf "$proj"
}

test_cli_reinstall_is_a_fresh_inode() {
    start "install-cli.sh re-install replaces the destination rather than overwriting it (gh #173)"
    local proj prefix; proj="$(make_project bothwire)"; prefix="$WORK/cli-reinstall"
    comp_env "$WORK/cli-reinstall-comp"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    check "first install exits 0" "$RC" 0

    # Stand a witness on the installed inode before re-installing over it.
    printf 'sentinel' > "$prefix/bin/bothwire"
    ln "$prefix/bin/bothwire" "$WORK/cli-witness"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    check "re-install over an existing binary exits 0" "$RC" 0
    check_exec "re-install leaves a working binary" "$prefix/bin/bothwire"
    check_replaced_not_overwritten "$prefix/bin/bothwire" "$WORK/cli-witness"
    rm -rf "$proj"
}

test_cli_accepts_prefix_forms() {
    start "install-cli.sh accepts --prefix=X and the PREFIX env var"
    local proj; proj="$(make_project bothwire)"
    comp_env "$WORK/cli-forms-comp"

    run_installer "$proj/scripts/install-cli.sh" "--prefix=$WORK/cli-eq"
    check      "--prefix=X exits 0"  "$RC" 0
    check_exec "--prefix=X installs" "$WORK/cli-eq/bin/bothwire"

    SUDO_LOG="$WORK/sudo.env"; : > "$SUDO_LOG"; export SUDO_LOG
    PATH="$SHIM:$PATH" SKIP_BUILD=1 PREFIX="$WORK/cli-env" \
        "$proj/scripts/install-cli.sh" > "$WORK/out.env" 2>&1
    check      "PREFIX env exits 0"  "$?" 0
    check_exec "PREFIX env installs" "$WORK/cli-env/bin/bothwire"
    rm -rf "$proj"
}

test_cli_rejects_unknown_argument() {
    start "install-cli.sh rejects an unknown argument"
    local proj; proj="$(make_project bothwire)"
    run_installer "$proj/scripts/install-cli.sh" --oops
    check      "exits 2"          "$RC" 2
    check_grep "names the argument" "Unknown argument" "$OUT"
    rm -rf "$proj"
}

test_cli_missing_binary_is_actionable() {
    start "install-cli.sh explains a missing build instead of installing nothing"
    local proj; proj="$(make_project bothwire)"
    rm -f "$proj/bothwire-ui/src-tauri/target/release/bothwire"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$WORK/cli-nobin"
    check      "exits 1"                      "$RC" 1
    check_grep "names the build command"      "cargo build --release --bin bothwire" "$OUT"
    check_missing "installs nothing"          "$WORK/cli-nobin/bin/bothwire"
    rm -rf "$proj"
}

test_finds_the_build_in_cargo_target_dir() {
    start "the installers look where CARGO_TARGET_DIR put the build"
    local bin proj dir
    for bin in bothwire bothwire-mcp; do
        proj="$(make_project "$bin")"
        mv "$proj/bothwire-ui/src-tauri/target" "$proj/elsewhere"
        for dir in "$proj/elsewhere" ../../elsewhere; do
            local script=install-cli.sh
            [ "$bin" = bothwire ] || script=install-mcp.sh
            CARGO_TARGET_DIR="$dir" run_installer "$proj/scripts/$script" --prefix "$proj/prefix"
            check      "$bin, $dir: exits 0"     "$RC" 0
            check_exec "$bin, $dir: installed"   "$proj/prefix/bin/$bin"
            rm -rf "$proj/prefix"
        done
        rm -rf "$proj"
    done
}

test_cli_detects_a_binary_that_cannot_run() {
    start "install-cli.sh fails when the installed copy cannot execute (gh #173)"
    # 137 = SIGKILL, exactly what a stale macOS code-signature cache produces.
    local proj; proj="$(make_project bothwire 137)"
    comp_env "$WORK/cli-dead-comp"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$WORK/cli-dead"
    check      "exits non-zero" "$([ "$RC" != 0 ] && echo yes || echo no)" "yes"
    check_grep "says the binary does not execute" "does not execute" "$OUT"
    rm -rf "$proj"
}

test_cli_escalates_only_when_it_must() {
    start "install-cli.sh escalates when the destination is unwritable, and fails loudly"
    local proj prefix; proj="$(make_project bothwire)"
    # A prefix whose parent is a regular file: mkdir -p fails with ENOTDIR for
    # root and non-root alike, so this case behaves the same everywhere —
    # including on the CI runner, which runs as root.
    prefix="$WORK/blocked/prefix"
    mkdir -p "$WORK/blocked" && rm -rf "$WORK/blocked" && : > "$WORK/blocked"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    check      "exits non-zero"          "$([ "$RC" != 0 ] && echo yes || echo no)" "yes"
    check_grep "tried to escalate"       "mkdir" "$SUDO_LOG"
    check_missing "installs nothing"     "$prefix/bin/bothwire"
    rm -rf "$proj"; rm -f "$WORK/blocked"
}

# ── install-mcp.sh ───────────────────────────────────────────────────────────

test_mcp_registers_the_installed_path() {
    start "install-mcp.sh registers the INSTALLED path, never target/ (gh #163)"
    local proj prefix; proj="$(make_project bothwire-mcp)"; prefix="$WORK/mcp-reg"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"

    check      "exits 0"                 "$RC" 0
    check_exec "binary installed"        "$prefix/bin/bothwire-mcp"
    check_grep "removed the stale entry" "mcp remove bothwire" "$CLAUDE_LOG"
    check_grep "registered the stable path" "mcp add bothwire -s user -- $prefix/bin/bothwire-mcp" \
               "$CLAUDE_LOG"
    # The whole point of gh #163: a `cargo clean` must not be able to break it.
    check_no_grep "never registers a target/ path" "target/release" "$CLAUDE_LOG"
    check "no sudo for a writable prefix" "$(lines "$SUDO_LOG")" "0"
    rm -rf "$proj"
}

test_mcp_honours_register_and_name() {
    start "install-mcp.sh honours REGISTER=0 and MCP_NAME"
    local proj; proj="$(make_project bothwire-mcp)"

    SUDO_LOG="$WORK/sudo.mcp0"; : > "$SUDO_LOG"
    CLAUDE_LOG="$WORK/claude.mcp0"; : > "$CLAUDE_LOG"
    export SUDO_LOG CLAUDE_LOG
    PATH="$SHIM:$PATH" SKIP_BUILD=1 REGISTER=0 \
        "$proj/scripts/install-mcp.sh" --prefix "$WORK/mcp-noreg" > "$WORK/out.mcp0" 2>&1
    check      "REGISTER=0 exits 0"        "$?" 0
    check_exec "REGISTER=0 still installs" "$WORK/mcp-noreg/bin/bothwire-mcp"
    check      "REGISTER=0 calls no claude" "$(lines "$CLAUDE_LOG")" "0"

    CLAUDE_LOG="$WORK/claude.mcpname"; : > "$CLAUDE_LOG"; export CLAUDE_LOG
    PATH="$SHIM:$PATH" SKIP_BUILD=1 MCP_NAME=bothwire-dev \
        "$proj/scripts/install-mcp.sh" --prefix "$WORK/mcp-name" > "$WORK/out.mcpname" 2>&1
    check      "MCP_NAME exits 0"        "$?" 0
    check_grep "MCP_NAME reaches claude" "mcp add bothwire-dev" "$CLAUDE_LOG"
    rm -rf "$proj"
}

test_mcp_survives_a_missing_claude_cli() {
    start "install-mcp.sh still installs when the claude CLI is absent"
    local proj bin; proj="$(make_project bothwire-mcp)"
    # A PATH with our shim dir but no `claude` in it, plus the system dirs the
    # script needs. Removing the shim's claude is enough — nothing else on this
    # PATH provides one in CI, and if the box has a real claude we skip.
    if command -v claude >/dev/null 2>&1 && [ "$(command -v claude)" != "$SHIM/claude" ]; then
        ok "skipped: a real claude CLI is on PATH"
        rm -rf "$proj"; return 0
    fi
    bin="$WORK/noclaude"; mkdir -p "$bin"; cp "$SHIM/sudo" "$bin/sudo"

    SUDO_LOG="$WORK/sudo.noclaude"; : > "$SUDO_LOG"; export SUDO_LOG
    PATH="$bin:$PATH" SKIP_BUILD=1 \
        "$proj/scripts/install-mcp.sh" --prefix "$WORK/mcp-noclaude" > "$WORK/out.noclaude" 2>&1
    check      "exits 0"                  "$?" 0
    check_exec "installs the binary"      "$WORK/mcp-noclaude/bin/bothwire-mcp"
    check_grep "prints the manual command" "claude mcp add bothwire -s user" "$WORK/out.noclaude"
    rm -rf "$proj"
}

test_mcp_reinstall_is_a_fresh_inode() {
    start "install-mcp.sh re-install replaces the destination rather than overwriting it (gh #163/#173)"
    local proj prefix; proj="$(make_project bothwire-mcp)"; prefix="$WORK/mcp-reinstall"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    check "first install exits 0" "$RC" 0

    printf 'sentinel' > "$prefix/bin/bothwire-mcp"
    ln "$prefix/bin/bothwire-mcp" "$WORK/mcp-witness"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    check "re-install exits 0" "$RC" 0
    check_exec "re-install leaves a working binary" "$prefix/bin/bothwire-mcp"
    check_replaced_not_overwritten "$prefix/bin/bothwire-mcp" "$WORK/mcp-witness"
    rm -rf "$proj"
}

test_mcp_missing_binary_is_actionable() {
    start "install-mcp.sh explains a missing build instead of registering nothing"
    local proj; proj="$(make_project bothwire-mcp)"
    rm -f "$proj/bothwire-ui/src-tauri/target/release/bothwire-mcp"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$WORK/mcp-nobin"
    check      "exits 1"                 "$RC" 1
    check_grep "names the build command" "cargo build --release --bin bothwire-mcp" "$OUT"
    check      "registers nothing"       "$(lines "$CLAUDE_LOG")" "0"
    rm -rf "$proj"
}

test_mcp_rejects_unknown_argument() {
    start "install-mcp.sh rejects an unknown argument"
    local proj; proj="$(make_project bothwire-mcp)"
    run_installer "$proj/scripts/install-mcp.sh" --oops
    check      "exits 2"            "$RC" 2
    check_grep "names the argument" "Unknown argument" "$OUT"
    rm -rf "$proj"
}

test_mcp_escalates_only_when_it_must() {
    start "install-mcp.sh fails loudly on an unwritable destination"
    local proj prefix; proj="$(make_project bothwire-mcp)"
    prefix="$WORK/mcp-blocked/prefix"
    rm -rf "$WORK/mcp-blocked"; : > "$WORK/mcp-blocked"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    check      "exits non-zero"        "$([ "$RC" != 0 ] && echo yes || echo no)" "yes"
    check_grep "tried to escalate"     "mkdir" "$SUDO_LOG"
    check_missing "installs nothing"   "$prefix/bin/bothwire-mcp"
    check      "registers nothing"     "$(lines "$CLAUDE_LOG")" "0"
    rm -rf "$proj"; rm -f "$WORK/mcp-blocked"
}

# ── Left over from Binate (gh #368) ──────────────────────────────────────────

# Files of an old install under $1, in the directories comp_env made for $2.
make_old_install() {
    local f
    for f in "$1/bin/binate" "$1/bin/binate-mcp" "$1/share/man/man1/binate.1" \
             "$2/bash/binate" "$2/zsh/_binate" "$2/fish/binate.fish"; do
        mkdir -p "$(dirname "$f")"; echo old > "$f"
    done
}

test_cli_names_an_old_install() {
    start "install-cli.sh prints how to remove an old binate, and removes nothing"
    local proj prefix comp cmd; proj="$(make_project bothwire)"
    prefix="$WORK/old cli"; comp="$WORK/old-cli-comp"
    comp_env "$comp"; make_old_install "$prefix" "$comp"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    check "exits 0" "$RC" 0
    check "one command for each of the 5 files" "$(grep -c '^    rm ' "$OUT")" 5
    check_grep "says that nothing was removed" "Nothing was removed" "$OUT"
    check_no_grep "leaves the MCP server to install-mcp.sh" "binate-mcp" "$OUT"
    check_file "old binary is still there" "$prefix/bin/binate"
    check_file "old man page is still there" "$prefix/share/man/man1/binate.1"

    # The commands work as printed, on a path with a space in it.
    while IFS= read -r cmd; do eval "$cmd"; done < <(grep '^    rm ' "$OUT")
    check_missing "the commands remove the binary"      "$prefix/bin/binate"
    check_missing "the commands remove the man page"    "$prefix/share/man/man1/binate.1"
    check_missing "the commands remove the completions" "$comp/zsh/_binate"
    check_exec "and leave the new binary alone" "$prefix/bin/bothwire"

    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    check_no_grep "then it says nothing about it" "Binate" "$OUT"
    rm -rf "$proj"
}

test_mcp_names_an_old_install() {
    start "install-mcp.sh prints how to remove an old binate-mcp and its registration"
    local proj prefix; proj="$(make_project bothwire-mcp)"; prefix="$WORK/new-mcp"
    make_old_install "$WORK/old-mcp" "$WORK/old-mcp-comp"

    OLD_PREFIXES="$WORK/elsewhere:$WORK/old-mcp" CLAUDE_HAS=binate \
        run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    check "exits 0" "$RC" 0
    check_grep "names the binary under another prefix" "^    rm $WORK/old-mcp/bin/binate-mcp\$" "$OUT"
    check_grep "names the registration" "^    claude mcp remove binate\$" "$OUT"
    check_no_grep "leaves the CLI to install-cli.sh" "bin/binate\$" "$OUT"
    check_file "removes no file" "$WORK/old-mcp/bin/binate-mcp"
    check_no_grep "removes no registration" "mcp remove binate" "$CLAUDE_LOG"

    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    check_no_grep "says nothing without an old install" "Binate" "$OUT"
    rm -rf "$proj"
}

# ── uninstall-*.sh ───────────────────────────────────────────────────────────

test_uninstall_removes_what_was_installed() {
    start "uninstall-{cli,mcp}.sh remove the new files, and only those"
    local proj prefix comp; prefix="$WORK/uninstall"; comp="$WORK/uninstall-comp"
    comp_env "$comp"; make_old_install "$prefix" "$comp"
    proj="$(make_project bothwire)"
    run_installer "$proj/scripts/install-cli.sh" --prefix "$prefix"
    run_installer "$proj/scripts/uninstall-cli.sh" --prefix "$prefix"
    check "uninstall-cli.sh exits 0" "$RC" 0
    check_missing "binary"           "$prefix/bin/bothwire"
    check_missing "man page"         "$prefix/share/man/man1/bothwire.1"
    check_missing "bash completions" "$comp/bash/bothwire"
    check_missing "zsh completions"  "$comp/zsh/_bothwire"
    check_missing "fish completions" "$comp/fish/bothwire.fish"
    check_file    "the old binary stays" "$prefix/bin/binate"
    rm -rf "$proj"

    proj="$(make_project bothwire-mcp)"
    run_installer "$proj/scripts/install-mcp.sh" --prefix "$prefix"
    run_installer "$proj/scripts/uninstall-mcp.sh" --prefix "$prefix"
    check "uninstall-mcp.sh exits 0" "$RC" 0
    check_missing "MCP binary" "$prefix/bin/bothwire-mcp"
    check_file    "the old MCP binary stays" "$prefix/bin/binate-mcp"
    check "unregisters the new name only" "$(cat "$CLAUDE_LOG")" "mcp remove bothwire -s user"
    rm -rf "$proj"
}

# ── Run ──────────────────────────────────────────────────────────────────────

echo "==> Installer tests (scripts/{install,uninstall}-{cli,mcp}.sh)"

test_cli_installs_full_layout
test_cli_reinstall_is_a_fresh_inode
test_cli_accepts_prefix_forms
test_cli_rejects_unknown_argument
test_cli_missing_binary_is_actionable
test_finds_the_build_in_cargo_target_dir
test_cli_detects_a_binary_that_cannot_run
test_cli_escalates_only_when_it_must

test_mcp_registers_the_installed_path
test_mcp_honours_register_and_name
test_mcp_survives_a_missing_claude_cli
test_mcp_reinstall_is_a_fresh_inode
test_mcp_missing_binary_is_actionable
test_mcp_rejects_unknown_argument
test_mcp_escalates_only_when_it_must

test_cli_names_an_old_install
test_mcp_names_an_old_install
test_uninstall_removes_what_was_installed

echo ""
if [ "$FAILED" -eq 0 ]; then
    echo "==> $PASSED assertions passed."
    exit 0
fi
echo "==> $FAILED failed, $PASSED passed." >&2
exit 1
