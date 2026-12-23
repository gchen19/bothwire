#!/bin/bash
# Build the universal (Apple Silicon + Intel) macOS app, .dmg, CLI and MCP
# server. Everything lands in target/universal-apple-darwin/release.
#
#   scripts/release/build-macos.sh        (after `npm ci` in bothwire-ui/)
#
# `tauri build --target universal-apple-darwin` joins the two architectures of
# the app binary only, and then fails to bundle `bothwire` and `bothwire-mcp`
# because it never made universal copies of them. So those two are built and
# joined first; Tauri's own cargo runs then reuse the same objects.
set -euo pipefail

cd "$(dirname "$0")/../../bothwire-ui"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

# What Tauri will set from bundle.macOS.minimumSystemVersion. It has to match,
# or the binaries differ in the macOS they accept and everything builds twice.
MACOSX_DEPLOYMENT_TARGET="$(node -p "require('./src-tauri/tauri.conf.json').bundle.macOS?.minimumSystemVersion ?? '11.0'")"
export MACOSX_DEPLOYMENT_TARGET

target_dir="$(cd src-tauri && cargo metadata --locked --no-deps --format-version 1 \
    | node -p 'JSON.parse(require("fs").readFileSync(0, "utf8")).target_directory')"
out="$target_dir/universal-apple-darwin/release"
mkdir -p "$out"

# The shared library embeds the frontend, so it has to exist before the CLI is
# built; Tauri is then told not to build it a second time.
npm run build
(cd src-tauri && rustup target add "${TARGETS[@]}")
for target in "${TARGETS[@]}"; do
    (cd src-tauri && cargo build --release --locked --target "$target" \
        --features tauri/custom-protocol --bin bothwire --bin bothwire-mcp)
done
for bin in bothwire bothwire-mcp; do
    lipo -create -output "$out/$bin" \
        "$target_dir/aarch64-apple-darwin/release/$bin" \
        "$target_dir/x86_64-apple-darwin/release/$bin"
done

npx tauri build --target universal-apple-darwin --bundles app,dmg \
    --config '{"build":{"beforeBuildCommand":null}}' -- --locked

for bin in bothwire bothwire-mcp bothwire-ui; do
    lipo "$out/$bin" -verify_arch arm64 x86_64
done
# The Intel half cannot be tried natively here; Rosetta runs it when present.
if arch -x86_64 /usr/bin/true 2>/dev/null; then
    arch -x86_64 "$out/bothwire" --version
    arch -x86_64 "$out/bothwire-mcp" --version
else
    echo "no Rosetta: the Intel half was built but not run"
fi
echo "built $out for macOS $MACOSX_DEPLOYMENT_TARGET and later"
