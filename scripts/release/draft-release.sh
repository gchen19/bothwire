#!/bin/bash
# The GitHub Release end of release.yml (gh #367).
#
#   draft-release.sh assert-unpublished     fail if $TAG is already public
#   draft-release.sh assemble <dist>        fail unless every asset is there,
#                                           then write <dist>/SHA256SUMS
#   draft-release.sh merged-prs             print GitHub's list of the pull
#                                           requests since the last release;
#                                           nothing for the first release
#   draft-release.sh publish <dist> <notes> create the draft, or replace the
#                                           assets of an existing draft
#
# "publish" never makes anything public: that is a person pressing Publish on
# the draft. Once they have, every command here refuses to touch it, because
# people have downloaded those files and checked them against that SHA256SUMS.
#
# Environment: TAG, RELEASE_REPO (owner/name), GH_TOKEN; and GITHUB_REPOSITORY, the
# source repository, for merged-prs and for a new draft there.
set -euo pipefail

REQUIRED=(
    'Bothwire_*.dmg' 'Bothwire-macos-*.app.tar.gz' 'bothwire-macos-*' 'bothwire-mcp-macos-*'
    'Bothwire_*-setup.exe' 'Bothwire_*.msi' 'bothwire-ui-windows-*.exe' 'bothwire-windows-*.exe' 'bothwire-mcp-windows-*.exe'
    'Bothwire_*.deb' 'Bothwire-*.rpm' 'bothwire-ui-linux-*' 'bothwire-linux-*' 'bothwire-mcp-linux-*'
    bothwire-mcp.mcpb server.json
    LICENSE NOTICE THIRD-PARTY-NOTICES.txt
)

# absent | draft | published. Anything else gh says (no network, bad token) is
# an error: "could not look" must not be read as "does not exist".
release_state() {
    local out
    if out="$(gh release view "$TAG" --repo "$RELEASE_REPO" --json isDraft --jq .isDraft 2>&1)"; then
        case "$out" in
            true) echo draft ;;
            false) echo published ;;
            *) echo "::error::unexpected answer from gh: $out" >&2; return 1 ;;
        esac
    elif [[ "$out" == *"release not found"* ]]; then
        echo absent
    else
        echo "::error::could not look up release $TAG: $out" >&2
        return 1
    fi
}

refuse_published() {
    echo "::error::$TAG is already published in $RELEASE_REPO and will not be changed. Release the fix as a new version." >&2
    exit 1
}

cmd_assert_unpublished() {
    local state
    state="$(release_state)"
    [ "$state" != published ] || refuse_published
    # A read-only token cannot see drafts, so it reports one as absent.
    echo "$TAG is not published"
}

cmd_assemble() {
    cd "$1"
    local missing=0 pattern
    for pattern in "${REQUIRED[@]}"; do
        if ! compgen -G "$pattern" >/dev/null; then
            echo "::error::the release has no file matching $pattern" >&2
            missing=1
        fi
    done
    [ "$missing" -eq 0 ] || exit 1
    rm -f SHA256SUMS
    local sums
    if command -v sha256sum >/dev/null; then sums="$(sha256sum -- *)"; else sums="$(shasum -a 256 -- *)"; fi
    printf '%s\n' "$sums" | tee SHA256SUMS
}

# Without an earlier release GitHub would list every pull request ever merged. So
# the start is always named here: the last release, and for a full release the
# last full one.
cmd_merged_prs() {
    local flags=(--exclude-drafts) previous
    case "$TAG" in *-*) ;; *) flags+=(--exclude-pre-releases) ;; esac
    previous="$(gh release list --repo "$RELEASE_REPO" "${flags[@]}" --limit 1 --json tagName --jq '.[].tagName')"
    if [ -z "$previous" ]; then
        echo "no release before $TAG, so no list of pull requests" >&2
        return
    fi
    gh api "repos/$GITHUB_REPOSITORY/releases/generate-notes" \
        -f tag_name="$TAG" -f previous_tag_name="$previous" --jq .body
}

cmd_publish() {
    local dist="$1" notes="$2" state asset
    state="$(release_state)"
    case "$state" in
        published) refuse_published ;;
        absent)
            local flags=(--draft --title "Bothwire $TAG" --notes-file "$notes")
            case "$TAG" in *-*) flags+=(--prerelease) ;; esac
            # In a separate downloads repository the tag does not exist yet.
            [ "$RELEASE_REPO" != "${GITHUB_REPOSITORY:-}" ] || flags+=(--verify-tag)
            gh release create "$TAG" --repo "$RELEASE_REPO" "${flags[@]}" "$dist"/*
            echo "created draft $TAG" ;;
        draft)
            # Its notes stay: somebody may have edited them.
            gh release upload "$TAG" "$dist"/* --repo "$RELEASE_REPO" --clobber
            gh release view "$TAG" --repo "$RELEASE_REPO" --json assets --jq '.assets[].name' |
                while IFS= read -r asset; do
                    [ -e "$dist/$asset" ] || gh release delete-asset "$TAG" "$asset" --repo "$RELEASE_REPO" --yes </dev/null
                done
            echo "replaced the assets of draft $TAG" ;;
    esac
}

: "${TAG:=}" "${RELEASE_REPO:=}"
case "${1:-}:$#" in
    assert-unpublished:1) cmd_assert_unpublished ;;
    assemble:2) cmd_assemble "$2" ;;
    merged-prs:1) cmd_merged_prs ;;
    publish:3) cmd_publish "$2" "$3" ;;
    *) sed -n '4,12s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
