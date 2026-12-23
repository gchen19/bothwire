#!/bin/bash
# Fail if a Linux binary needs a newer glibc than the packages declare (gh #364).
#
#   check-glibc.sh <binary>...
#
# glibc refuses to start a program that names a symbol version it does not have,
# weak symbols included, so one newer symbol is enough to break every older
# distribution. The floor is the `libc6 (>= X)` in tauri.linux.conf.json, so what
# the .deb promises and what this checks cannot differ. GLIBC_FLOOR overrides it.
set -euo pipefail

[ $# -gt 0 ] || { echo "usage: $0 <binary>..." >&2; exit 2; }

conf="$(cd "$(dirname "$0")/../.." && pwd)/bothwire-ui/src-tauri/tauri.linux.conf.json"
floor="${GLIBC_FLOOR:-$(sed -n 's/.*libc6 (>= \([0-9.]*\)).*/\1/p' "$conf")}"
[ -n "$floor" ] || { echo "::error::no 'libc6 (>= X)' in $conf" >&2; exit 1; }

status=0
for bin in "$@"; do
    symbols="$(objdump -T "$bin")"
    needs="$(grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' <<< "$symbols" | sed 's/GLIBC_//' | sort -uV | tail -1 || true)"
    if [ -z "$needs" ]; then
        echo "::error::$bin has no glibc symbol versions; is it a dynamically linked Linux binary?" >&2
        status=1
    elif [ "$(printf '%s\n%s\n' "$needs" "$floor" | sort -V | tail -1)" != "$floor" ]; then
        echo "::error::$bin needs glibc $needs, but the packages promise $floor:" >&2
        grep -F "GLIBC_$needs" <<< "$symbols" | awk '{print "    " $NF}' | sort -u >&2
        status=1
    else
        echo "$bin: needs glibc $needs, floor $floor"
    fi
done
exit $status
