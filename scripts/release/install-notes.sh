#!/bin/bash
# Print the "Installing" section of a release's notes (see RELEASE.md).
#
# The words live in one place, docs/InstallingARelease.md, between
# `<!-- begin:NAME -->` and `<!-- end:NAME -->` markers; this script picks the
# sections that apply to this build, so the release page and the docs cannot
# drift apart.
#
#   install-notes.sh            print the notes for this build
#   install-notes.sh --check    fail unless every section exists (preflight)
#
# Inputs (environment; anything but "true" counts as false):
#   MACOS_NOTARIZED   the .app and CLIs are Developer ID-signed and notarized.
#                     When false, the Gatekeeper "Open Anyway" steps are
#                     included.
#   WINDOWS_SIGNED    WINDOWS_SIGN_COMMAND signed the installers and CLIs.
#                     When false, the SmartScreen steps are included.
#   INSTALL_DOC       the source file (default: docs/InstallingARelease.md beside
#                     this script's repository root)
#
# Signing a platform later removes its steps from the notes with no edit here.

set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
doc="${INSTALL_DOC:-$root/docs/InstallingARelease.md}"
SECTIONS=(verify macos-unsigned windows-unsigned linux)

section() {
    local name="$1" out
    out="$(awk -v b="<!-- begin:$name -->" -v e="<!-- end:$name -->" '
        $0 == e { inside = 0; found_end = 1 }
        inside  { print }
        $0 == b { inside = 1; found_begin = 1 }
        END     { if (!found_begin || !found_end) exit 3 }' "$doc")" || {
        echo "install-notes: section '$name' is missing from $doc" >&2
        return 1
    }
    [ -n "$out" ] || { echo "install-notes: section '$name' in $doc is empty" >&2; return 1; }
    printf '%s\n' "$out"
}

if [ "${1:-}" = --check ]; then
    for s in "${SECTIONS[@]}"; do section "$s" >/dev/null; done
    echo "install-notes: all ${#SECTIONS[@]} sections present in $doc"
    exit 0
fi

want=(verify)
[ "${MACOS_NOTARIZED:-false}" = true ] || want+=(macos-unsigned)
[ "${WINDOWS_SIGNED:-false}" = true ] || want+=(windows-unsigned)
want+=(linux)

echo "## Installing"
echo
if [ "${MACOS_NOTARIZED:-false}" != true ] || [ "${WINDOWS_SIGNED:-false}" != true ]; then
    echo "This release is not code-signed on every platform, so the first launch"
    echo "shows a warning. The steps below get past it."
    echo
fi
for s in "${want[@]}"; do
    section "$s"
    echo
done
