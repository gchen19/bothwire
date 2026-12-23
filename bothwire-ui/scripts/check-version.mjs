#!/usr/bin/env node
// Version consistency check — single-sources the app version off Cargo.toml.
//
// Source of truth: `bothwire-ui/src-tauri/Cargo.toml` [package] version.
//   - The `bothwire` CLI and `bothwire-mcp` derive their version from it via
//     CARGO_PKG_VERSION (clap `version`).
//   - `tauri.conf.json` intentionally OMITS `version`, so Tauri v2 falls back
//     to Cargo.toml for the bundle/installer/About version.
//   - `package.json` version is used only by npm/vite; this check keeps it in
//     lockstep with Cargo.toml (there is no build-time derivation for it).
//
// Fails (exit 1) if package.json drifts from Cargo.toml, if tauri.conf.json
// re-introduces its own `version` key, or — when a release tag is supplied via
// `--tag vX.Y.Z` / $GITHUB_REF_NAME / $GITHUB_REF — if the tag does not match.
//
// Usage:
//   node scripts/check-version.mjs            # drift check (CI on every PR)
//   node scripts/check-version.mjs --tag v1.2.3   # + tag-match check (release)

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const scriptDir = dirname(fileURLToPath(import.meta.url));
const uiDir = join(scriptDir, '..');

const cargoPath = join(uiDir, 'src-tauri', 'Cargo.toml');
const pkgPath = join(uiDir, 'package.json');
const tauriConfPath = join(uiDir, 'src-tauri', 'tauri.conf.json');

const errors = [];

// --- source of truth: Cargo.toml [package] version ---
const cargoToml = readFileSync(cargoPath, 'utf8');
// Scope to the [package] table so we don't grab a dependency's version.
const pkgSection = cargoToml.split(/^\[/m).find((s) => s.startsWith('package]'));
const cargoMatch = pkgSection && pkgSection.match(/^\s*version\s*=\s*"([^"]+)"/m);
if (!cargoMatch) {
  console.error(`✗ could not read [package] version from ${cargoPath}`);
  process.exit(1);
}
const source = cargoMatch[1];

// --- package.json must match ---
const pkg = JSON.parse(readFileSync(pkgPath, 'utf8'));
if (pkg.version !== source) {
  errors.push(
    `package.json version "${pkg.version}" != Cargo.toml "${source}" ` +
      `(run: npm version ${source} --no-git-tag-version, or edit package.json)`
  );
}

// --- tauri.conf.json must NOT carry its own version (single-sourcing) ---
const tauriConf = JSON.parse(readFileSync(tauriConfPath, 'utf8'));
if (Object.prototype.hasOwnProperty.call(tauriConf, 'version')) {
  errors.push(
    `tauri.conf.json defines its own "version" ("${tauriConf.version}") — remove it so ` +
      `Tauri derives the bundle version from Cargo.toml (single source of truth)`
  );
}

// --- optional: git tag must match the source of truth ---
const argTag = process.argv.includes('--tag')
  ? process.argv[process.argv.indexOf('--tag') + 1]
  : undefined;
// Only treat the ref as a release tag when it actually is one. On pull_request /
// push-to-branch events GITHUB_REF_NAME is the branch or PR merge ref (e.g.
// "153/merge"), which must NOT be mistaken for a version tag.
const refTag = process.env.GITHUB_REF?.startsWith('refs/tags/')
  ? process.env.GITHUB_REF_NAME || process.env.GITHUB_REF.slice('refs/tags/'.length)
  : undefined;
const tag = argTag || refTag;
if (tag) {
  const tagVersion = tag.replace(/^v/, '');
  if (tagVersion !== source) {
    errors.push(
      `git tag "${tag}" (=> ${tagVersion}) != Cargo.toml version "${source}" — ` +
        `bump Cargo.toml/package.json before tagging`
    );
  }
}

if (errors.length) {
  console.error('✗ version consistency check failed:');
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}

console.log(
  `✓ version consistent: ${source} ` +
    `(Cargo.toml = source of truth; package.json matches; tauri.conf.json derives)` +
    (tag ? ` — tag ${tag} OK` : '')
);
