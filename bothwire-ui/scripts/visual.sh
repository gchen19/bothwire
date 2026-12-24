#!/usr/bin/env bash
# Compare the app's screens with the images in e2e/visual/baseline, pixel by pixel.
#
#   scripts/visual.sh             compare
#   scripts/visual.sh --update    make new images, then check that they reproduce
#
# Runs in a container with fixed fonts and a fixed web engine
# (e2e/visual/Dockerfile), so a screen that did not change draws the same pixels.
# Needs Docker and an x86-64 processor with AVX2 and FMA: without those, WebKitGTK
# draws some edges a shade differently. What differs is left in e2e/visual/.tmp/diff.
#
# Rust, npm and build files are kept in ${BOTHWIRE_VISUAL_CACHE:-~/.cache/bothwire-visual}.
set -euo pipefail

SPEC=e2e/specs/visual.e2e.ts

if [[ "${1:-}" == --inside ]]; then
  # In the container. The checkout arrives as a tar archive on standard input.
  if ! grep -qw avx2 /proc/cpuinfo || ! grep -qw fma /proc/cpuinfo; then
    echo "visual.sh: this processor has no AVX2 and FMA, so it cannot reproduce the images." >&2
    exit 1
  fi
  mkdir -p /tmp/bothwire && cd /tmp/bothwire && tar -xf - && cd bothwire-ui
  grep -m1 'model name' /proc/cpuinfo
  rustup toolchain install
  npm ci --no-audit --no-fund
  RUNNER_TOOL_CACHE=/cache GITHUB_PATH=/tmp/path ../scripts/ci-cargo-tool.sh tauri-driver 2.0.5
  PATH="$(cat /tmp/path):$PATH"
  export BOTHWIRE_E2E_VISUAL=1

  if [[ "${2:-}" == --update ]]; then
    UPDATE_VISUAL_BASELINE=1 bash scripts/e2e.sh --spec "$SPEC"
    cp e2e/visual/baseline/*.png /out/baseline/
  fi
  status=0
  bash scripts/e2e.sh --spec "$SPEC" || status=$?
  rm -rf /out/.tmp
  if [[ -d e2e/visual/.tmp ]]; then cp -r e2e/visual/.tmp /out/; fi
  exit "$status"
fi

case "${1:-}" in
  "" | --update) ;;
  *) sed -n '2,13s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."

# Named after its recipe, so it is built once per recipe. CI starts with an empty
# machine and keeps the image in this file.
image="bothwire-visual:$(cat .node-version e2e/visual/Dockerfile | git hash-object --stdin)"
file="${BOTHWIRE_VISUAL_IMAGE_FILE:-}"
if [[ -n "$file" && -e "$file" ]]; then zstd -dc "$file" | docker load; fi
if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build --platform linux/amd64 --build-arg "NODE_VERSION=$(cat .node-version)" -t "$image" - < e2e/visual/Dockerfile
  if [[ -n "$file" ]]; then docker save "$image" | zstd -q -T0 -f -o "$file"; fi
fi

cache="${BOTHWIRE_VISUAL_CACHE:-$HOME/.cache/bothwire-visual}"
mkdir -p "$cache"
# Tracked files and new ones, as they are on disk; nothing that .gitignore names.
# Not a mount of the checkout: node_modules belongs to this system, not that one.
cd ..
git ls-files -z -co --exclude-standard |
  while IFS= read -r -d '' path; do [[ -e "$path" ]] && printf '%s\0' "$path"; done |
  tar --null -T - -cf - |
  docker run --rm -i --init --platform linux/amd64 --shm-size 1g \
    --user "$(id -u):$(id -g)" \
    -e HOME=/cache -e CARGO_HOME=/cache/cargo -e RUSTUP_HOME=/cache/rustup \
    -e CARGO_TARGET_DIR=/cache/target -e npm_config_cache=/cache/npm \
    -v "$cache:/cache" -v "$PWD/bothwire-ui/e2e/visual:/out" \
    -v "$PWD/bothwire-ui/scripts/visual.sh:/visual.sh:ro" \
    "$image" bash /visual.sh --inside "${1:-}"
