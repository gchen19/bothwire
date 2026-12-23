#!/bin/bash
# Stage standalone release binaries under their published asset names (gh #142).
#
#   <name>-<os>-<arch>        e.g. bothwire-linux-x86_64, bothwire-mcp-macos-aarch64
#
# Used by the Linux and macOS jobs of .github/workflows/release.yml; the Windows
# job does the same thing inline in PowerShell (and appends `.exe`). It lives in
# a script rather than in the workflow so the naming can be run — and is run —
# outside a tag push, which is the only thing that triggers the Release workflow.
#
# Usage:
#   scripts/stage-release-binaries.sh <cargo-release-dir> <dist-dir> [binary...]
#
#   <cargo-release-dir>  where cargo left the binaries (…/src-tauri/target/release)
#   <dist-dir>           where the renamed copies go (created if absent)
#   [binary...]          which to stage (default: bothwire bothwire-mcp)
#
# Environment:
#   RELEASE_ARCH   override the arch component. Unset, it is the arch of the Rust
#                  host triple — i.e. what a plain `cargo build` on this machine
#                  produced — never a hardcoded guess about the runner. A job
#                  that passes `--target` (the gh #143 arch matrix: `universal`,
#                  a cross-built `aarch64`) must set this to match, because the
#                  host triple no longer describes its output.
#   RELEASE_VERSION  the version both binaries must report (gh #367). Unset, the
#                  smoke test only checks that they report one.
#   SKIP_SMOKE=1   do not execute the staged binaries. Needed only when they are
#                  not runnable on the build machine (cross builds, again #143).
#
# Signing (gh #139 macOS, gh #140 Windows) is deliberately absent. When it
# lands, it signs the files in <cargo-release-dir> BEFORE this script runs, so
# what is staged — and later hashed into SHA256SUMS — is the signed binary.

set -euo pipefail

if [ $# -lt 2 ]; then
    echo "usage: $0 <cargo-release-dir> <dist-dir> [binary...]" >&2
    exit 2
fi

SRC_DIR="$1"
DIST_DIR="$2"
shift 2
if [ $# -gt 0 ]; then
    BINARIES=("$@")
else
    BINARIES=(bothwire bothwire-mcp)
fi

case "$(uname -s)" in
    Linux)  OS=linux ;;
    Darwin) OS=macos ;;
    *)
        echo "Error: unsupported OS '$(uname -s)' — Windows stages inline in release.yml." >&2
        exit 1
        ;;
esac

ARCH="${RELEASE_ARCH:-}"
if [ -z "$ARCH" ]; then
    # `host: x86_64-unknown-linux-gnu` → `x86_64`; `host: aarch64-apple-darwin` → `aarch64`.
    HOST_TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
    ARCH="${HOST_TRIPLE%%-*}"
fi
if [ -z "$ARCH" ]; then
    echo "Error: could not derive the architecture from 'rustc -vV'; set RELEASE_ARCH." >&2
    exit 1
fi

mkdir -p "$DIST_DIR"

for bin in "${BINARIES[@]}"; do
    src="$SRC_DIR/$bin"
    dst="$DIST_DIR/$bin-$OS-$ARCH"
    if [ ! -f "$src" ]; then
        # Hard failure, not a skip: a release missing `bothwire-mcp` is the bug
        # this script exists to end.
        echo "Error: $src not found — was it built?" >&2
        exit 1
    fi
    cp "$src" "$dst"
    chmod 755 "$dst"
    echo "staged $dst"
done

[ "${SKIP_SMOKE:-0}" = "1" ] && exit 0

# Smoke: a staged asset has to at least start, and be the version it is released
# as. The GUI binary is not launched.
check_version() {
    local name="$1" bin="$2" got ok=1
    got="$("$bin" --version </dev/null)" || ok=0
    if [ -n "${RELEASE_VERSION:-}" ]; then
        [ "$got" = "$name $RELEASE_VERSION" ] || ok=0
    else
        [[ "$got" == "$name "* ]] || ok=0
    fi
    if [ "$ok" -eq 0 ]; then
        echo "Error: $bin --version printed '$got', expected '$name ${RELEASE_VERSION:-<version>}'" >&2
        exit 1
    fi
    echo "$got"
}
for bin in "${BINARIES[@]}"; do
    dst="$DIST_DIR/$bin-$OS-$ARCH"
    case "$bin" in
        bothwire)
            check_version bothwire "$dst"
            ;;
        bothwire-mcp)
            check_version bothwire-mcp "$dst"
            # And it has to serve: one `initialize` round-trip over stdio;
            # stdin EOF then ends it.
            REQ='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"release-smoke","version":"0"}}}'
            RESP="$(printf '%s\n' "$REQ" | "$dst" 2>/dev/null || true)"
            case "$RESP" in
                *'"name":"bothwire-mcp"'*) echo "bothwire-mcp answered initialize" ;;
                *)
                    echo "Error: $dst did not answer an MCP initialize. Got: ${RESP:-<nothing>}" >&2
                    exit 1
                    ;;
            esac
            ;;
    esac
done
