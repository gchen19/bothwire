#!/bin/bash
# Tests for scripts/stage-release-binaries.sh (gh #142).
#
# The Release workflow runs only on a `v*` tag, so the naming and the
# "missing binary is fatal" rule would otherwise first be exercised by a real
# release. Hermetic and well under a second: stub binaries stand in for the
# cargo outputs, so nothing here builds anything or touches target/.
#
# Usage: ./scripts/test-stage-release.sh

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
STAGE="$SCRIPT_DIR/stage-release-binaries.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

PASS=0
FAIL=0
ok()   { PASS=$((PASS + 1)); echo "  ok   $1"; }
fail() { FAIL=$((FAIL + 1)); echo "  FAIL $1"; }
check() { if eval "$2"; then ok "$1"; else fail "$1"; fi; }

case "$(uname -s)" in
    Linux)  OS=linux ;;
    Darwin) OS=macos ;;
    *) echo "unsupported OS"; exit 1 ;;
esac
HOST_ARCH="$(rustc -vV | sed -n 's/^host: //p')"
HOST_ARCH="${HOST_ARCH%%-*}"

# A fake cargo release dir: a CLI and an MCP server that answer --version, the
# latter also `initialize` the way the real one identifies itself, and a GUI binary
# that must never be executed by the smoke step.
make_release_dir() {
    local dir="$1"
    mkdir -p "$dir"
    printf '#!/bin/sh\necho "bothwire 9.9.9"\n' > "$dir/bothwire"
    printf '#!/bin/sh\n[ "$1" = --version ] && { echo "bothwire-mcp 9.9.9"; exit; }\nread -r _\necho '"'"'{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"bothwire-mcp","version":"9.9.9"}}}'"'"'\n' > "$dir/bothwire-mcp"
    printf '#!/bin/sh\ntouch "%s/gui-was-launched"\n' "$WORK" > "$dir/bothwire-ui"
    chmod +x "$dir/bothwire" "$dir/bothwire-mcp" "$dir/bothwire-ui"
}

echo "== default set, arch derived from the Rust host triple =="
make_release_dir "$WORK/rel"
"$STAGE" "$WORK/rel" "$WORK/dist1" >/dev/null 2>&1
check "exits 0" "[ $? -eq 0 ]"
check "bothwire-$OS-$HOST_ARCH staged" "[ -x '$WORK/dist1/bothwire-$OS-$HOST_ARCH' ]"
check "bothwire-mcp-$OS-$HOST_ARCH staged" "[ -x '$WORK/dist1/bothwire-mcp-$OS-$HOST_ARCH' ]"
check "nothing else staged" "[ \"\$(ls '$WORK/dist1' | wc -l)\" -eq 2 ]"

echo "== explicit set includes the GUI binary, which is not executed =="
"$STAGE" "$WORK/rel" "$WORK/dist2" bothwire-ui bothwire bothwire-mcp >/dev/null 2>&1
check "exits 0" "[ $? -eq 0 ]"
check "bothwire-ui-$OS-$HOST_ARCH staged" "[ -f '$WORK/dist2/bothwire-ui-$OS-$HOST_ARCH' ]"
check "GUI binary was not launched" "[ ! -e '$WORK/gui-was-launched' ]"

echo "== RELEASE_ARCH overrides the derived arch (gh #143 seam) =="
RELEASE_ARCH=universal "$STAGE" "$WORK/rel" "$WORK/dist3" >/dev/null 2>&1
check "exits 0" "[ $? -eq 0 ]"
check "bothwire-mcp-$OS-universal staged" "[ -f '$WORK/dist3/bothwire-mcp-$OS-universal' ]"

echo "== a missing binary is fatal, not skipped =="
make_release_dir "$WORK/rel-nomcp"
rm "$WORK/rel-nomcp/bothwire-mcp"
"$STAGE" "$WORK/rel-nomcp" "$WORK/dist4" >/dev/null 2>&1
check "exits non-zero" "[ $? -ne 0 ]"

echo "== an MCP binary that does not answer initialize is fatal =="
make_release_dir "$WORK/rel-mute"
printf '#!/bin/sh\n[ "$1" = --version ] && echo "bothwire-mcp 9.9.9"\nexit 0\n' > "$WORK/rel-mute/bothwire-mcp"
"$STAGE" "$WORK/rel-mute" "$WORK/dist5" >/dev/null 2>&1
check "exits non-zero" "[ $? -ne 0 ]"
SKIP_SMOKE=1 "$STAGE" "$WORK/rel-mute" "$WORK/dist6" >/dev/null 2>&1
check "SKIP_SMOKE=1 stages without executing" "[ $? -eq 0 ] && [ -f '$WORK/dist6/bothwire-mcp-$OS-$HOST_ARCH' ]"

echo "== RELEASE_VERSION must be what both binaries report (gh #367) =="
RELEASE_VERSION=9.9.9 "$STAGE" "$WORK/rel" "$WORK/dist8" >/dev/null 2>&1
check "the right version passes" "[ $? -eq 0 ]"
RELEASE_VERSION=9.9.10 "$STAGE" "$WORK/rel" "$WORK/dist9" >/dev/null 2>&1
check "another version is fatal" "[ $? -ne 0 ]"

echo "== a CLI that cannot run is fatal =="
make_release_dir "$WORK/rel-badcli"
printf '#!/bin/sh\nexit 3\n' > "$WORK/rel-badcli/bothwire"
"$STAGE" "$WORK/rel-badcli" "$WORK/dist7" >/dev/null 2>&1
check "exits non-zero" "[ $? -ne 0 ]"

echo ""
echo "$PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
