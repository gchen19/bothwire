#!/usr/bin/env node
// Repo-hygiene check — refuses to let machine-specific paths and dependency
// trees be tracked (gh #283).
//
// Two rules, each one closing a hole that actually opened:
//
//   1. No tracked path under a dependency/build directory. `bothwire-ui/.gitignore`
//      once said `node_modules/` *with a trailing slash*, which matches a
//      directory and not a symlink, so an agent worktree's link to the primary
//      checkout's `node_modules` showed as untracked and a `git add -A` swept it
//      in. `.gitignore` has no effect on already-tracked files, so the later fix
//      landed one merge too late to remove it.
//
//   2. No tracked symlink whose target is an absolute path. That is the sharper
//      half of the same bug: `bothwire-ui/node_modules` pointed at
//      `/home/<user>/<checkout>/…/node_modules`, which resolves on exactly
//      one machine. CI never noticed because the self-hosted runners *are* that
//      machine — it would have broken on the first clone anywhere else.
//
// Runs from the repo root regardless of cwd, and needs nothing but git.
//
// Usage: node scripts/check-tracked-files.mjs

import { execFileSync } from 'node:child_process';

const git = (...args) =>
  execFileSync('git', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });

const repoRoot = git('rev-parse', '--show-toplevel').trim();
const run = (...args) => git('-C', repoRoot, ...args);

/** Directories whose contents are produced, never authored. */
const FORBIDDEN_DIRS = ['node_modules', 'target', 'dist', '.venv', '__pycache__'];
const forbidden = new RegExp(`(^|/)(${FORBIDDEN_DIRS.map((d) => d.replace('.', '\\.')).join('|')})(/|$)`);

const errors = [];

// `-s` gives us the mode, so one listing answers both questions.
const entries = run('ls-files', '-s')
  .split('\n')
  .filter(Boolean)
  .map((line) => {
    const [meta, path] = line.split('\t');
    const [mode, oid] = meta.split(/\s+/);
    return { mode, oid, path };
  });

for (const { path } of entries.filter((e) => forbidden.test(e.path))) {
  errors.push(
    `${path} is tracked, but lives under a generated directory ` +
      `(${FORBIDDEN_DIRS.join(', ')}) — run: git rm --cached "${path}"`
  );
}

for (const { oid, path } of entries.filter((e) => e.mode === '120000')) {
  const target = run('cat-file', '-p', oid).trim();
  if (target.startsWith('/')) {
    errors.push(
      `${path} is a tracked symlink to the absolute path "${target}" — it resolves ` +
        `on one machine only. Use a relative target, or untrack it: git rm --cached "${path}"`
    );
  }
}

if (errors.length) {
  console.error('✗ repo hygiene check failed:');
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}

console.log(
  `✓ repo hygiene: ${entries.length} tracked files, none under ` +
    `${FORBIDDEN_DIRS.join('/')}, no absolute-path symlinks`
);
