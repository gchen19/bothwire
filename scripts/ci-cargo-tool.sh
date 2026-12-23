#!/usr/bin/env bash
# Put a pinned cargo tool on PATH for the rest of a CI job (gh #369).
#
#   scripts/ci-cargo-tool.sh cargo-audit 0.22.1
#
# Installs into the runner's own tool cache, not ~/.cargo/bin: that directory
# belongs to whoever owns the machine, and a rustup reinstall there once took
# these tools away from every job. Installed once per version, then reused.
set -euo pipefail

name="${1:?usage: ci-cargo-tool.sh <crate> <version>}"
version="${2:?usage: ci-cargo-tool.sh <crate> <version>}"
cache="${RUNNER_TOOL_CACHE:?RUNNER_TOOL_CACHE is not set; this script is for GitHub Actions}"
root="$cache/cargo-tools/$name-$version"

if [ -x "$root/bin/$name" ]; then
  echo "$name $version: already installed"
else
  # --root keeps cargo's install record beside the binary, so a wiped or
  # half-finished directory is rebuilt rather than believed to be installed.
  cargo install --locked --force --root "$root" --version "$version" "$name"
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$root/bin" >> "$GITHUB_PATH"
fi
