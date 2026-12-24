#!/usr/bin/env bash
# Put a pinned cargo tool on PATH for the rest of a CI job (gh #369).
#
#   scripts/ci-cargo-tool.sh cargo-audit 0.22.1
#
# Runs on Linux, macOS and Windows (Git Bash). It installs under
# $RUNNER_TOOL_CACHE/cargo-tools, which build.yml caches between runs, and
# builds the tool only when that exact version is not there yet.
set -euo pipefail

name="${1:?usage: ci-cargo-tool.sh <crate> <version>}"
version="${2:?usage: ci-cargo-tool.sh <crate> <version>}"
cache="${RUNNER_TOOL_CACHE:?RUNNER_TOOL_CACHE is not set; this script is for GitHub Actions}"
root="$cache/cargo-tools/$name-$version"

if [ -x "$root/bin/$name" ] || [ -x "$root/bin/$name.exe" ]; then
  echo "$name $version: already installed"
else
  # --root keeps cargo's install record beside the binary, so a wiped or
  # half-finished directory is rebuilt rather than believed to be installed.
  cargo install --locked --force --root "$root" --version "$version" "$name"
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$root/bin" >> "$GITHUB_PATH"
fi
