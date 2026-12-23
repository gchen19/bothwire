#!/bin/bash
# macOS signing + notarization for the Release workflow (gh #139).
#
# Every subcommand is a no-op that succeeds when no Apple certificate is
# configured, so the same workflow runs today (unsigned) and later (signed)
# without edits. What turns signing on is the presence of secrets, not a flag.
#
#   setup               import the Developer ID certificate into a throwaway
#                       keychain and export what `tauri build` reads. With no
#                       certificate, exports APPLE_SIGNING_IDENTITY=- so Tauri
#                       ad-hoc signs the .app (an unsealed bundle is reported
#                       as "damaged" by Gatekeeper; an ad-hoc one gets the
#                       normal "Open Anyway" path instead).
#   sign-binaries F...  Developer ID-sign standalone binaries (hardened runtime,
#                       secure timestamp) and notarize them, when credentials
#                       allow. Fails if setup announced notarization and it did
#                       not happen. Bare Mach-O files cannot be stapled;
#                       Gatekeeper checks the ticket online on first run.
#   cleanup             delete the keychain and restore the search list. Run
#                       with `if: always()`: on a self-hosted runner a leaked
#                       keychain would outlive the job.
#
# Inputs (environment; all optional):
#   APPLE_CERTIFICATE            base64 of the Developer ID Application .p12
#   APPLE_CERTIFICATE_PASSWORD   its export password
#   APPLE_SIGNING_IDENTITY       identity name; found in the .p12 when unset
#   Notarization, either an App Store Connect API key (preferred) ...
#   APPLE_API_ISSUER, APPLE_API_KEY (key id), APPLE_API_KEY_P8 (file contents;
#   setup writes it to a file and exports APPLE_API_KEY_PATH for later steps)
#   ... or an Apple ID with an app-specific password:
#   APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID
#
# Outputs go to $GITHUB_ENV / $GITHUB_OUTPUT when those are set (Actions),
# otherwise to stdout, so the decisions can be checked without a Mac:
#   env -i PATH=$PATH scripts/release/macos-signing.sh setup

set -euo pipefail

TMP="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
KEYCHAIN="$TMP/bothwire-release.keychain-db"
SEARCH_LIST_SAVE="$TMP/bothwire-release.keychain-search-list"

emit_env() { if [ -n "${GITHUB_ENV:-}" ]; then echo "$1=$2" >> "$GITHUB_ENV"; else echo "env $1=$2"; fi; }
emit_out() { if [ -n "${GITHUB_OUTPUT:-}" ]; then echo "$1=$2" >> "$GITHUB_OUTPUT"; else echo "output $1=$2"; fi; }

notary_mode() {
    if [ -n "${APPLE_API_ISSUER:-}" ] && [ -n "${APPLE_API_KEY:-}" ] && [ -n "${APPLE_API_KEY_P8:-}${APPLE_API_KEY_PATH:-}" ]; then
        echo api-key
    elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
        echo apple-id
    else
        echo none
    fi
}

cmd_setup() {
    if [ -z "${APPLE_CERTIFICATE:-}" ]; then
        echo "No APPLE_CERTIFICATE: building unsigned (ad-hoc signed .app, not notarized)."
        emit_env APPLE_SIGNING_IDENTITY -
        emit_out signed false
        emit_out notarized false
        return 0
    fi

    umask 077 # the certificate and API key are written to disk below
    local kc_pass p12
    kc_pass="$(openssl rand -hex 24)"
    p12="$TMP/bothwire-release.p12"
    printf '%s' "$APPLE_CERTIFICATE" | base64 --decode > "$p12"

    security list-keychains -d user | sed 's/^ *//; s/"//g' > "$SEARCH_LIST_SAVE"
    security create-keychain -p "$kc_pass" "$KEYCHAIN"
    security set-keychain-settings -lut 3600 "$KEYCHAIN"
    security unlock-keychain -p "$kc_pass" "$KEYCHAIN"
    security import "$p12" -k "$KEYCHAIN" -P "${APPLE_CERTIFICATE_PASSWORD:-}" -T /usr/bin/codesign
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$kc_pass" "$KEYCHAIN" >/dev/null
    # shellcheck disable=SC2046
    security list-keychains -d user -s "$KEYCHAIN" $(cat "$SEARCH_LIST_SAVE")
    rm -f "$p12"

    local identity="${APPLE_SIGNING_IDENTITY:-}"
    if [ -z "$identity" ]; then
        identity="$(security find-identity -v -p codesigning "$KEYCHAIN" \
            | sed -n 's/.*"\(Developer ID Application:[^"]*\)".*/\1/p' | head -1)"
    fi
    if [ -z "$identity" ]; then
        echo "::error::the certificate in APPLE_CERTIFICATE holds no 'Developer ID Application' identity" >&2
        exit 1
    fi
    echo "Signing as: $identity"
    emit_env APPLE_SIGNING_IDENTITY "$identity"
    emit_out signed true

    # Tauri notarizes the .app itself when these are in its environment.
    # They are exported only when complete: Tauri treats a variable that is
    # present but empty as "notarize with nothing" and fails the build.
    # BOTHWIRE_NOTARIZED makes sign-binaries keep the promise made here: the
    # release notes drop the quarantine steps on the strength of it.
    case "$(notary_mode)" in
        api-key)
            local p8="$TMP/AuthKey_${APPLE_API_KEY}.p8"
            printf '%s\n' "$APPLE_API_KEY_P8" > "$p8"
            emit_env APPLE_API_ISSUER "$APPLE_API_ISSUER"
            emit_env APPLE_API_KEY "$APPLE_API_KEY"
            emit_env APPLE_API_KEY_PATH "$p8"
            emit_env BOTHWIRE_NOTARIZED true
            emit_out notarized true ;;
        apple-id)
            emit_env APPLE_ID "$APPLE_ID"
            emit_env APPLE_PASSWORD "$APPLE_PASSWORD"
            emit_env APPLE_TEAM_ID "$APPLE_TEAM_ID"
            emit_env BOTHWIRE_NOTARIZED true
            emit_out notarized true ;;
        none)
            echo "::warning::signed but NOT notarized: no notarization credentials. Gatekeeper will still block a downloaded copy."
            emit_out notarized false ;;
    esac
}

cmd_sign_binaries() {
    local identity="${APPLE_SIGNING_IDENTITY:--}"
    if [ "$identity" = "-" ]; then
        echo "Unsigned build: leaving the linker's ad-hoc signature on $*"
        return 0
    fi
    local f
    for f in "$@"; do
        codesign --force --options runtime --timestamp --sign "$identity" "$f"
        codesign --verify --strict --verbose=2 "$f"
    done

    local mode
    mode="$(notary_mode)"
    if [ "$mode" = none ] && [ "${BOTHWIRE_NOTARIZED:-}" = true ]; then
        echo "::error::setup announced a notarized release, but the credentials did not reach sign-binaries" >&2
        exit 1
    elif [ "$mode" = none ]; then
        echo "::warning::standalone binaries signed but not notarized"
        return 0
    fi
    # notarytool takes one archive; ditto -c archives one source, so stage.
    local stage="$TMP/bothwire-binaries-notarize" zip="$TMP/bothwire-binaries-notarize.zip"
    rm -rf "$stage" "$zip"; mkdir -p "$stage"; cp "$@" "$stage/"
    ditto -c -k --keepParent "$stage" "$zip"
    local credentials result
    if [ "$mode" = api-key ]; then
        credentials=(--key "${APPLE_API_KEY_PATH:-$TMP/AuthKey_${APPLE_API_KEY}.p8}"
            --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
    else
        credentials=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
    fi
    # Read the verdict rather than trust the exit status, which reports whether
    # the submission was processed.
    result="$(xcrun notarytool submit "$zip" --wait "${credentials[@]}" 2>&1)" || { echo "$result" >&2; exit 1; }
    echo "$result"
    if ! grep -q 'status: Accepted' <<< "$result"; then
        echo "::error::Apple did not accept the standalone binaries for notarization" >&2
        exit 1
    fi
    rm -rf "$stage" "$zip"
}

cmd_cleanup() {
    if [ -f "$SEARCH_LIST_SAVE" ]; then
        # shellcheck disable=SC2046
        security list-keychains -d user -s $(cat "$SEARCH_LIST_SAVE") || true
        rm -f "$SEARCH_LIST_SAVE"
    fi
    if [ -e "$KEYCHAIN" ]; then
        security delete-keychain "$KEYCHAIN" || true
    fi
    rm -f "$TMP"/AuthKey_*.p8
}

case "${1:-}" in
    setup) shift; cmd_setup "$@" ;;
    sign-binaries) shift; cmd_sign_binaries "$@" ;;
    cleanup) shift; cmd_cleanup "$@" ;;
    notary-mode) notary_mode ;;
    *) echo "usage: $0 setup | sign-binaries <file>... | cleanup | notary-mode" >&2; exit 2 ;;
esac
