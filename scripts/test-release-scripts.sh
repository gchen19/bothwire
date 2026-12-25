#!/bin/bash
# Tests for the scripts release.yml and docs/dev/RELEASING.md rely on (gh #364,
# #367): the version bump, the glibc floor, macOS signing, the MCP bundle and the
# draft release.
#
# They otherwise run only on a `v*` tag, and signing not even then until there
# is a certificate. Hermetic, a few seconds, Linux or macOS: gh, codesign,
# security, xcrun, ditto and objdump are stubs that record how they were called.
# The Windows signer has its own: scripts/release/test-windows-sign.ps1.
#
# Usage: ./scripts/test-release-scripts.sh

set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
PASS=0
FAIL=0
check() { if eval "$2"; then PASS=$((PASS + 1)); echo "  ok   $1"; else FAIL=$((FAIL + 1)); echo "  FAIL $1"; fi; }

mkdir "$WORK/bin"
stub() { { echo '#!/bin/bash'; cat; } > "$WORK/bin/$1"; chmod +x "$WORK/bin/$1"; }
export CALLS="$WORK/calls"
STUB_PATH="$WORK/bin:$PATH"

echo "== bump-version: the version the files already have =="
tree="$WORK/tree"
mkdir -p "$tree/bothwire-ui/scripts" "$tree/bothwire-ui/src-tauri" "$tree/scripts/release"
cp "$ROOT"/bothwire-ui/scripts/{bump,check}-version.mjs "$tree/bothwire-ui/scripts/"
cp "$ROOT"/bothwire-ui/package{,-lock}.json "$tree/bothwire-ui/"
cp "$ROOT"/bothwire-ui/src-tauri/{Cargo.toml,Cargo.lock,tauri.conf.json} "$tree/bothwire-ui/src-tauri/"
cp "$ROOT/scripts/release/changelog-section.sh" "$tree/scripts/release/"
printf '# Changelog\n\n## [Unreleased]\n\n### Added\n- A thing.\n' > "$tree/CHANGELOG.md"
current="$(node -p "require('$ROOT/bothwire-ui/package.json').version")"
bump() { node "$tree/bothwire-ui/scripts/bump-version.mjs" "$@"; }
snapshot() { (cd "$tree" && cat bothwire-ui/package*.json bothwire-ui/src-tauri/Cargo.*); }
before="$(snapshot)"
bump "$current" > "$WORK/out" 2>&1
check "is accepted while it has no changelog section" "[ $? -eq 0 ]"
check "changes nothing but the changelog" '[ "$(snapshot)" = "$before" ] && grep -q "^updated CHANGELOG.md" "$WORK/out" && ! grep -q "^updated bothwire-ui" "$WORK/out"'
check "leaves a section the Release workflow accepts" '"$tree/scripts/release/changelog-section.sh" "v$current" | grep -q "A thing"'
check "keeps an empty Unreleased heading above it" 'grep -q "^## \[Unreleased\]$" "$tree/CHANGELOG.md"'
changelog="$(cat "$tree/CHANGELOG.md")"
bump "$current" > "$WORK/out" 2>&1
check "is refused once it has one" "[ $? -ne 0 ]"
check "and that leaves the changelog alone" '[ "$(cat "$tree/CHANGELOG.md")" = "$changelog" ]'

echo "== bump-version: a new version =="
bump 98.7.6 > "$WORK/out" 2>&1
check "is refused with an empty Unreleased section" "[ $? -ne 0 ]"
check "and writes no file" '[ "$(snapshot)" = "$before" ]'
printf '# Changelog\n\n## [Unreleased]\n\n### Fixed\n- Another.\n\n## [%s] - 2026-01-01\n\n- Old.\n' "$current" > "$tree/CHANGELOG.md"
bump 98.7.6 > "$WORK/out" 2>&1
check "is accepted" "[ $? -eq 0 ]"
check "reaches every manifest" 'node "$tree/bothwire-ui/scripts/check-version.mjs" --tag v98.7.6 >/dev/null && grep -A1 "^name = \"bothwire-ui\"" "$tree/bothwire-ui/src-tauri/Cargo.lock" | grep -q 98.7.6'

echo "== check-glibc =="
stub objdump <<'S'
case "$2" in
    *new)    echo '0 DF *UND* 0 (GLIBC_2.39) pidfd_getpid'; echo '0 DF *UND* 0 (GLIBC_2.2.5) read' ;;
    *weak)   echo '0  w   DF *UND* 0 (GLIBC_2.39) pidfd_spawnp' ;;
    *old)    echo '0 DF *UND* 0 (GLIBC_2.4) a'; echo '0 DF *UND* 0 (GLIBC_2.35) b'; echo '0 DF *UND* 0 (GLIBC_2.2.5) c' ;;
    *static) echo 'no dynamic symbols' ;;
esac
S
glibc() { PATH="$STUB_PATH" "$ROOT/scripts/release/check-glibc.sh" "$@" > "$WORK/out" 2>&1; }
glibc a.old; check "a binary at the floor passes" "[ $? -eq 0 ]"
glibc a.old a.new; check "one newer symbol fails" "[ $? -ne 0 ]"
check "and is named" 'grep -q pidfd_getpid "$WORK/out"'
glibc a.weak; check "a weak one fails too: the loader does not care" "[ $? -ne 0 ]"
glibc a.static; check "a file with no versions is not a pass" "[ $? -ne 0 ]"
GLIBC_FLOOR=2.3 glibc a.old; check "versions compare as numbers (2.35 > 2.4 > 2.3)" "[ $? -ne 0 ]"

echo "== macOS signing =="
stub security <<'S'
[ "$1" = find-identity ] && echo '  1) ABC "Developer ID Application: Test (TEAM)"'
exit 0
S
stub codesign <<'S'
echo "codesign $*" >> "$CALLS"
S
stub ditto <<'S'
touch "${@: -1}"
S
stub xcrun <<'S'
echo "xcrun $*" >> "$CALLS"
echo "  status: ${NOTARY_STATUS:-Accepted}"
S
# Runs setup and then sign-binaries the way two workflow steps do: the second
# sees only what the first wrote to GITHUB_ENV.
sign() {
    : > "$CALLS"; : > "$WORK/env"; : > "$WORK/output"
    rm -rf "$WORK/tmp"; mkdir "$WORK/tmp"; echo bin > "$WORK/tmp/bothwire"
    env -i PATH="$STUB_PATH" CALLS="$CALLS" RUNNER_TEMP="$WORK/tmp" GITHUB_ENV="$WORK/env" GITHUB_OUTPUT="$WORK/output" \
        "$@" "$ROOT/scripts/release/macos-signing.sh" setup > "$WORK/out" 2>&1 || return 90
    local passed=()
    while IFS= read -r line; do passed+=("$line"); done < "$WORK/env"
    env -i PATH="$STUB_PATH" CALLS="$CALLS" RUNNER_TEMP="$WORK/tmp" NOTARY_STATUS="${NOTARY_STATUS:-}" \
        ${DROP:+BOTHWIRE_NOTARIZED=true APPLE_SIGNING_IDENTITY=x} ${DROP:-"${passed[@]}"} \
        "$ROOT/scripts/release/macos-signing.sh" sign-binaries "$WORK/tmp/bothwire" >> "$WORK/out" 2>&1
}
CERT=(APPLE_CERTIFICATE=eA== APPLE_CERTIFICATE_PASSWORD=p)
API=(APPLE_API_ISSUER=issuer APPLE_API_KEY=KEYID APPLE_API_KEY_P8=secret)
sign A=1; check "no certificate: succeeds unsigned" '[ $? -eq 0 ] && [ ! -s "$CALLS" ] && grep -qx signed=false "$WORK/output"'
sign "${CERT[@]}" "${API[@]}"
check "API key: succeeds" "[ $? -eq 0 ]"
check "API key: the standalone binaries are submitted" 'grep -q "notarytool submit .*--key .*AuthKey_KEYID.p8 --key-id KEYID --issuer issuer" "$CALLS"'
check "API key: the key itself is not passed between steps" '! grep -q secret "$WORK/env"'
sign "${CERT[@]}" APPLE_ID=me APPLE_PASSWORD=pw APPLE_TEAM_ID=TEAM
check "Apple ID: the standalone binaries are submitted" '[ $? -eq 0 ] && grep -q "notarytool submit .*--apple-id me" "$CALLS"'
sign "${CERT[@]}"
check "certificate only: signed, and reported as not notarized" '[ $? -eq 0 ] && grep -q "^codesign --force" "$CALLS" && ! grep -q notarytool "$CALLS" && grep -qx notarized=false "$WORK/output"'
NOTARY_STATUS=Invalid sign "${CERT[@]}" "${API[@]}"
check "a rejected submission fails, whatever notarytool exits with" "[ $? -ne 0 ]"
DROP=A=1 sign "${CERT[@]}" "${API[@]}"
check "notarization announced but not possible fails" "[ $? -ne 0 ]"

echo "== MCP bundle =="
mkdir "$WORK/mcp"
for f in bothwire{,-mcp}-{macos-universal,linux-x86_64,windows-x86_64.exe}; do echo "$f" > "$WORK/mcp/$f"; done
mcpb() { python3 "$ROOT/scripts/release/build-mcpb.py" "$WORK/mcp" --version 1.2.3-4 --repo o/r > "$WORK/out" 2>&1; }
mcpb; check "is built" "[ $? -eq 0 ]"
cat > "$WORK/bundle.py" <<'P'
import hashlib, json, sys, zipfile
dist, snapshot, question = sys.argv[1:]
bundle = zipfile.ZipFile(f"{dist}/bothwire-mcp.mcpb")
manifest = json.loads(bundle.read("manifest.json"))
entry = json.load(open(f"{dist}/server.json", encoding="utf-8"))
package = entry["packages"][0]
config = manifest["server"]["mcp_config"]
if question == "programs":
    for system, asset in {"darwin": "macos-universal", "linux": "linux-x86_64", "win32": "windows-x86_64.exe"}.items():
        command = config["platform_overrides"].get(system, config)["command"].replace("${__dirname}/", "")
        for name, stem in {command: "bothwire-mcp", command.replace("bothwire-mcp", "bothwire"): "bothwire"}.items():
            assert name.startswith(f"server/{system}/"), name
            assert bundle.read(name).decode().strip() == f"{stem}-{asset}", name
            assert bundle.getinfo(name).external_attr >> 16 == 0o100755, name
elif question == "manifest":
    assert manifest["version"] == "1.2.3-4"
    assert {manifest["icon"], "LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"} <= set(bundle.namelist())
    assert set(manifest["compatibility"]["platforms"]) == {"darwin", "linux", "win32"}
elif question == "tools":
    basic = json.loads(open(snapshot, encoding="utf-8").read().split("---\n", 2)[2])
    assert {t["name"] for t in manifest["tools"]} == {t["name"] for t in basic}
elif question == "registry":
    assert entry["version"] == package["version"] == "1.2.3-4"
    assert package["identifier"] == "https://github.com/o/r/releases/download/v1.2.3-4/bothwire-mcp.mcpb"
    assert package["fileSha256"] == hashlib.sha256(open(f"{dist}/bothwire-mcp.mcpb", "rb").read()).hexdigest()
    assert len(entry["description"]) <= 100  # the registry's limit
P
bundle() { python3 "$WORK/bundle.py" "$WORK/mcp" "$ROOT/bothwire-ui/src-tauri/tests/snapshots/mcp_stdio__basic_tools_list.snap" "$1"; }
check "starts the right program on each system, with the CLI beside it" "bundle programs"
check "has the version, the icon and the licences" "bundle manifest"
check "names the tools that the server offers by default" "bundle tools"
check "the registry entry is for exactly this file" "bundle registry"
cp "$WORK/mcp/bothwire-mcp.mcpb" "$WORK/first.mcpb"; touch "$WORK/mcp"/*; mcpb
check "the same files give the same bundle" 'cmp -s "$WORK/first.mcpb" "$WORK/mcp/bothwire-mcp.mcpb"'
rm "$WORK/mcp/bothwire-windows-x86_64.exe"; mcpb
check "a missing program fails and is named" '[ $? -ne 0 ] && grep -q "bothwire-windows-x86_64.exe" "$WORK/out"'

echo "== draft release =="
# STATE holds absent, draft, published or broken; PREVIOUS the last release's tag.
stub gh <<'S'
case "$1 $2" in
    'release list')
        [ "$(cat "$STATE")" != broken ] || exit 1
        echo "gh $*" >> "$CALLS"
        echo "${PREVIOUS:-}" ;;
    'api '*) echo "gh $*" >> "$CALLS"; echo "* a merged pull request" ;;
    'release view')
        case "$(cat "$STATE"):$*" in
            absent:*) echo 'release not found' >&2; exit 1 ;;
            broken:*) echo 'error connecting to api.github.com' >&2; exit 1 ;;
            *isDraft*) [ "$(cat "$STATE")" = draft ] && echo true || echo false ;;
            *assets*) printf 'NOTICE\nold-name.dmg\n' ;;
        esac ;;
    *) echo "gh $*" >> "$CALLS" ;;
esac
S
export STATE="$WORK/state" TAG=v1.2.3 RELEASE_REPO=o/r GITHUB_REPOSITORY=o/r
draft() { echo "$1" > "$STATE"; shift; : > "$CALLS"; PATH="$STUB_PATH" "$ROOT/scripts/release/draft-release.sh" "$@" > "$WORK/out" 2>&1; }
dist="$WORK/dist"; mkdir "$dist"
for f in Bothwire_1.2.3_universal.dmg Bothwire-macos-universal.app.tar.gz bothwire-macos-universal bothwire-mcp-macos-universal \
    Bothwire_1.2.3_x64-setup.exe Bothwire_1.2.3_x64_en-US.msi bothwire-ui-windows-x86_64.exe bothwire-windows-x86_64.exe bothwire-mcp-windows-x86_64.exe \
    Bothwire_1.2.3_amd64.deb Bothwire-1.2.3-1.x86_64.rpm bothwire-ui-linux-x86_64 bothwire-linux-x86_64 bothwire-mcp-linux-x86_64 \
    bothwire-mcp.mcpb server.json LICENSE NOTICE THIRD-PARTY-NOTICES.txt; do echo "$f" > "$dist/$f"; done
draft absent assemble "$dist"
check "a full set of files is hashed" '[ $? -eq 0 ] && [ "$(wc -l < "$dist/SHA256SUMS")" -eq 19 ] && ! grep -q SHA256SUMS "$dist/SHA256SUMS"'
rm "$dist/bothwire-mcp-windows-x86_64.exe"
draft absent assemble "$dist"
check "a missing binary fails and is named" '[ $? -ne 0 ] && grep -q "bothwire-mcp-windows" "$WORK/out"'
draft absent assert-unpublished; check "assert-unpublished passes with no release" "[ $? -eq 0 ]"
draft draft assert-unpublished; check "and with a draft" "[ $? -eq 0 ]"
draft published assert-unpublished; check "but not once it is public" "[ $? -ne 0 ]"
draft broken assert-unpublished; check "nor when GitHub cannot be asked" "[ $? -ne 0 ]"
draft absent merged-prs
check "the first release: no list of pull requests" '[ $? -eq 0 ] && ! grep -q "gh api" "$CALLS" && ! grep -q "merged pull request" "$WORK/out"'
PREVIOUS=v1.2.2 draft absent merged-prs
check "later: the list starts at the last full release" '[ $? -eq 0 ] && grep -q "release list .*--exclude-drafts --exclude-pre-releases" "$CALLS" && grep -q "tag_name=v1.2.3 .*previous_tag_name=v1.2.2" "$CALLS" && grep -q "merged pull request" "$WORK/out"'
PREVIOUS=v1.2.2-1 TAG=v1.2.3-1 draft absent merged-prs
check "for a pre-release, at the last one of any kind" 'grep -q "previous_tag_name=v1.2.2-1" "$CALLS" && ! grep -q exclude-pre-releases "$CALLS"'
draft broken merged-prs; check "a failed look-up is not a first release" "[ $? -ne 0 ]"
draft absent publish "$dist" notes.md
check "no release: creates a draft of an existing tag" '[ $? -eq 0 ] && grep -q "release create v1.2.3 .*--draft .*--verify-tag" "$CALLS" && ! grep -q prerelease "$CALLS"'
TAG=v1.2.3-1 draft absent publish "$dist" notes.md
check "a numbered tag is a pre-release" 'grep -q -- --prerelease "$CALLS"'
draft draft publish "$dist" notes.md
check "a draft: replaces its files and drops stale ones" '[ $? -eq 0 ] && grep -q "release upload v1.2.3 .*--clobber" "$CALLS" && grep -q "delete-asset v1.2.3 old-name.dmg" "$CALLS" && ! grep -q "delete-asset v1.2.3 NOTICE" "$CALLS"'
draft published publish "$dist" notes.md
check "a published release: fails without changing it" '[ $? -ne 0 ] && [ ! -s "$CALLS" ]'

echo ""
echo "$PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
