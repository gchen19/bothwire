#!/usr/bin/env node
// Workflow safety check. A pull request can run code on whatever machine a
// workflow names, so in this repository that is only ever a GitHub-hosted one.
//
//   1. `runs-on:` is one of the images in HOSTED, written out. A list, a group or
//      an expression could name a self-hosted runner, so those fail too.
//   2. Every action is pinned to a full commit, with its version in a comment.
//   3. Nothing uses a trigger that runs pull request code with this repository's
//      rights, and permissions start from read-only.
//   4. Only release.yml may name a secret or give a job write access.
//   5. Nothing pastes text that a stranger wrote, such as a pull request's title,
//      into a script.
//   6. The release workflow uses no cache: caches are shared with other runs.
//
// This catches mistakes, not attackers: a pull request can edit this file as
// well. What stops those is having no self-hosted runner registered here.
//
// It reads lines, not YAML, and knows the usual ways to write these things. Others
// can pass, such as an escaped key ("runs\x2don"), and it does not look at container
// images. So read every change under .github/ yourself, whatever this says.
//
// Usage: node scripts/check-workflows.mjs     (any directory of the repository)

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

/** Images, never `-latest`: those move to a new system without a commit here. */
const HOSTED = ['ubuntu-22.04', 'ubuntu-24.04', 'macos-15', 'macos-15-intel', 'windows-2025'];

const root = execFileSync('git', ['rev-parse', '--show-toplevel'], { encoding: 'utf8' }).trim();
const errors = [];

function yamlFiles(dir) {
  if (!existsSync(join(root, dir))) return [];
  return readdirSync(join(root, dir), { recursive: true })
    .map((name) => `${dir}/${String(name).replaceAll('\\', '/')}`)
    .filter((name) => /\.ya?ml$/.test(name));
}

function checkUses(value, comment, fail) {
  if (value.startsWith('./.github/')) return;
  if (value.startsWith('./')) {
    fail(`${value}: keep local actions under .github/, where this check reads them`);
    return;
  }
  if (/\.ya?ml(@|$)/.test(value)) {
    fail(`${value}: a workflow from another repository chooses its own machines; copy the job here`);
  } else if (!/@[0-9a-f]{40}$/.test(value)) {
    fail(`${value}: pin the action to a full commit, with the version in a comment`);
  } else if (!/^#\s*v?\d/.test(comment)) {
    fail(`${value}: say which version this commit is, e.g. "# v1.2.3"`);
  }
}

const workflows = yamlFiles('.github/workflows');
for (const file of [...workflows, ...yamlFiles('.github/actions')]) {
  const lines = readFileSync(join(root, file), 'utf8').split(/\r?\n/);
  let topLevelPermissions = null;

  lines.forEach((line, i) => {
    const fail = (message) => errors.push(`${file}:${i + 1}: ${message}`);
    const [, code, comment = ''] = line.match(/^((?:[^#]|(?<=\S)#)*)(#.*)?$/);

    if (/self-hosted/i.test(code)) fail('names a self-hosted runner');

    if (/runs-on/.test(code)) {
      const label = code.match(/^\s+runs-on:\s+(\S+)\s*$/)?.[1];
      if (!HOSTED.includes(label)) {
        fail(`"${code.trim()}": runs-on has to be one of ${HOSTED.join(', ')}, on the same line`);
      }
    }

    const uses = code.match(/(?:^|[\s{,"'-])uses["']?\s*:\s*["']?([^\s"'},]+)?/);
    if (uses) checkUses(uses[1] ?? '', comment, fail);

    if (/\b(pull_request_target|workflow_run)\b/.test(code)) {
      fail('this trigger gives pull request code the rights of this repository');
    }
    if (/^permissions:/.test(code)) topLevelPermissions = i;
    if (/write-all/.test(code)) fail('grants every permission');

    if (!file.endsWith('/release.yml')) {
      if (/\bsecrets\b/.test(code)) fail('only release.yml may use a secret');
      if (/:\s*["']?write\b/.test(code)) fail('only release.yml may give a job write access');
    }
    if (/\bgithub\s*(\.\s*(event|head_ref)\b|\[|\))/.test(code)) {
      fail('text from the event can hold shell code; a pull request chooses it');
    }

    if (file.endsWith('/release.yml') && /uses:.*(actions\/cache|rust-cache)@|^\s+cache:/.test(code)) {
      fail('a release is built without caches');
    }
  });

  if (!workflows.includes(file)) continue;
  if (topLevelPermissions === null) {
    errors.push(`${file}: set top-level permissions ("contents: read", or {} and one per job)`);
  } else {
    const block = [lines[topLevelPermissions]];
    for (let i = topLevelPermissions + 1; /^\s/.test(lines[i] ?? ''); i++) block.push(lines[i]);
    if (/:\s*write\b/.test(block.join('\n'))) {
      errors.push(`${file}:${topLevelPermissions + 1}: give write access to one job, not to all of them`);
    }
  }
}

if (errors.length) {
  console.error('✗ workflow check failed:');
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}
console.log(`✓ workflows: ${workflows.length} files, hosted runners only, every action pinned`);
