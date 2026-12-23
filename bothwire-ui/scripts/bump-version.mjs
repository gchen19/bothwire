#!/usr/bin/env node
// Set Bothwire's version everywhere it lives, and date the changelog.
//
//   npm run release:bump -- 0.2.0          (or a pre-release, 0.2.0-1)
//   npm run release:bump -- 0.2.0 --dry-run
//
// Asking for the version the files already have is fine as long as it has no
// changelog section yet: that is how the first release is made, and it only
// dates the changelog (gh #367).
//
// `src-tauri/Cargo.toml` is the source of truth (check-version.mjs); this
// writes the same version into package.json, package-lock.json and the
// `bothwire` entry of Cargo.lock, and turns CHANGELOG.md's `## [Unreleased]`
// heading into `## [<version>] - <today>` with a fresh empty Unreleased above
// it. It only edits files: committing, tagging and pushing stay with a person,
// because a pushed tag starts a release build.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ui = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(ui, "..");
const args = process.argv.slice(2);
const dryRun = args.includes("--dry-run");
const version = args.find((a) => !a.startsWith("--"))?.replace(/^v/, "");

// The pre-release part must be a plain number: the Windows MSI bundler only
// accepts numeric pre-release identifiers (0.2.0-1 builds, 0.2.0-rc.1 fails
// the Windows job after the other platforms have already uploaded).
const SEMVER = /^\d+\.\d+\.\d+(-\d+)?$/;
if (!version || !SEMVER.test(version)) {
  console.error("usage: bump-version.mjs <x.y.z[-N]> [--dry-run]   (a pre-release is x.y.z-N, digits only, for the MSI)");
  process.exit(2);
}

const edits = [];
function edit(path, fn) {
  const before = readFileSync(path, "utf8");
  const after = fn(before);
  if (after !== before) edits.push([path, after]);
}
function replaceOnce(text, re, to, what) {
  if (!re.test(text)) throw new Error(`could not find ${what}`);
  return text.replace(re, to);
}

// Cargo.toml: the [package] version, not a dependency's.
edit(join(ui, "src-tauri/Cargo.toml"), (t) =>
  replaceOnce(t, /(\[package\][^[]*?\nversion\s*=\s*")[^"]+(")/, `$1${version}$2`, "[package] version in Cargo.toml"));

// Cargo.lock: the `bothwire-ui` package entry.
edit(join(ui, "src-tauri/Cargo.lock"), (t) =>
  replaceOnce(t, /(\[\[package\]\]\nname = "bothwire-ui"\nversion = ")[^"]+(")/, `$1${version}$2`, "bothwire-ui in Cargo.lock"));

edit(join(ui, "package.json"), (t) => {
  const j = JSON.parse(t);
  j.version = version;
  return JSON.stringify(j, null, 2) + "\n";
});

edit(join(ui, "package-lock.json"), (t) => {
  const j = JSON.parse(t);
  j.version = version;
  if (j.packages?.[""]) j.packages[""].version = version;
  return JSON.stringify(j, null, 2) + "\n";
});

const today = new Date().toISOString().slice(0, 10);
edit(join(root, "CHANGELOG.md"), (t) => {
  if (new RegExp(`^## \\[${version.replace(/\./g, "\\.")}\\]`, "m").test(t)) {
    throw new Error(`CHANGELOG.md already has a section for ${version}`);
  }
  const m = t.match(/^## \[Unreleased\]\n([\s\S]*?)(?=^## \[|(?![\s\S]))/m);
  if (!m) throw new Error("CHANGELOG.md has no '## [Unreleased]' heading");
  if (!m[1].trim()) throw new Error("CHANGELOG.md's Unreleased section is empty — write the notes first");
  return t.replace(/^## \[Unreleased\]\n/m, `## [Unreleased]\n\n## [${version}] - ${today}\n`);
});

for (const [path, text] of edits) {
  console.log(`${dryRun ? "would update" : "updated"} ${path.slice(root.length + 1)}`);
  if (!dryRun) writeFileSync(path, text);
}
console.log(`\nNext: review the diff, commit "release: v${version}", merge it, then tag:
  git tag v${version} && git push origin v${version}
See docs/dev/RELEASING.md.`);
