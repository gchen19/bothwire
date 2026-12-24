#!/bin/bash
# Print the CHANGELOG.md section for one version — the human-written half of a
# GitHub Release's notes. The Release workflow puts the install steps below it, and
# from the second release on GitHub's list of merged PRs.
#
#   scripts/release/changelog-section.sh v0.2.0 [CHANGELOG.md]
#
# Accepts the tag with or without its leading `v`. Exits 1 when the changelog
# has no `## [<version>]` heading, or the section under it is empty: a release
# with no notes is a release nobody wrote down, and the place to catch that is
# before the tag builds, not after it is public.
set -euo pipefail

tag="${1:?usage: $0 <tag> [CHANGELOG.md]}"
file="${2:-$(cd "$(dirname "$0")/../.." && pwd)/CHANGELOG.md}"
version="${tag#v}"

section="$(awk -v v="$version" '
    /^## \[/ {
        if (found) exit
        h = $0; sub(/^## \[/, "", h); sub(/\].*/, "", h)
        if (h == v) { found = 1; next }
    }
    found { print }
' "$file")"

# Trim leading/trailing blank lines.
section="$(printf '%s\n' "$section" | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}')"

if [ -z "$section" ]; then
    echo "::error::$file has no notes for $version. Add a '## [$version] - <date>' section (scripts: bothwire-ui/scripts/bump-version.mjs does this)." >&2
    exit 1
fi
printf '%s\n' "$section"
