// No #! line: a test imports this file, and Vite cannot strip one that ends in CRLF.
//
// Documentation link check. Needs git and nothing else: no network, no packages.
//
//   1. Every relative link and image in a tracked Markdown file leads to a
//      tracked file or directory, and its #anchor to a heading in that file.
//   2. Every `docs/….md` named anywhere else, such as in a code comment, exists.
//
// Links to other sites are not opened. Links to this repository on GitHub that
// point at a file on `main` are checked as if they were relative.
//
// Usage: node scripts/check-doc-links.mjs     (any directory of the repository)

import { execFileSync } from 'node:child_process';
import { readFileSync, realpathSync } from 'node:fs';
import { posix } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Not checked, each with its reason (a directory ends in `/`). */
export const SKIP = [
  ['legacy/', 'the retired Swift app, kept as it was'],
  ['.github/workflows/', 'names documents that move with the runners it describes'],
  ['bothwire-ui/scripts/e2e.ps1', 'names the setup guide of the Windows test machine'],
  ['bothwire-ui/scripts/provision-e2e.ps1', 'names the setup guide of the Windows test machine'],
  ['bothwire-ui/scripts/convert-runner-interactive.ps1', 'names the setup guide of the Windows test machine'],
  ['bothwire-ui/scripts/check-old-name.mjs', 'lists paths to forbid, not to follow'],
  ['bothwire-ui/src/__tests__/checkOldName.test.ts', 'makes up paths for its tests'],
  ['bothwire-ui/src/__tests__/checkDocLinks.test.ts', 'makes up paths for its tests'],
];

const REPO_FILE = /^https:\/\/github\.com\/gchen19\/bothwire\/(?:blob|tree)\/main\//;

/** The text with code blocks and code spans blanked, so examples are not links. */
function withoutCode(text) {
  let fence = null;
  return text
    .split('\n')
    .map((line) => {
      const mark = line.match(/^\s*(?:>\s*)*(`{3,}|~{3,})/)?.[1];
      if (fence) {
        if (mark && mark[0] === fence[0] && mark.length >= fence.length) fence = null;
        return '';
      }
      if (mark) {
        fence = mark;
        return '';
      }
      return line;
    })
    .join('\n')
    .replace(/(`+)(?!`)[^\n]*?[^`\n]\1(?!`)/g, (code) => ' '.repeat(code.length));
}

/** Link and image targets in Markdown, with their line numbers. */
export function linksIn(markdown) {
  const text = withoutCode(markdown);
  const found = [];
  const patterns = [
    /\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g, // [text](target "title")
    /^\s*\[[^\]]+\]:\s+<?(\S+?)>?(?:\s|$)/gm, // [name]: target
    /\b(?:src|srcset|href)="([^"\s]+)"/g, // HTML
  ];
  for (const pattern of patterns) {
    for (const m of text.matchAll(pattern)) {
      const at = m.index + m[0].indexOf(m[1]);
      found.push({ target: m[1], line: text.slice(0, at).split('\n').length });
    }
  }
  return found;
}

/** The anchors GitHub makes for the headings in `markdown`. */
export function anchorsIn(markdown) {
  const seen = new Map();
  const anchors = new Set();
  let fenced = false;
  for (const line of markdown.split('\n')) {
    if (/^\s*(`{3,}|~{3,})/.test(line)) fenced = !fenced;
    if (fenced) continue;
    for (const m of line.matchAll(/<a\s+(?:id|name)="([^"]+)"/g)) anchors.add(m[1]);
    const heading = line.match(/^#{1,6}\s+(.*?)\s*#*\s*$/)?.[1];
    if (heading === undefined) continue;
    const slug = heading
      .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
      .replace(/<[^>]+>/g, '')
      .trim()
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\p{M}_ -]/gu, '')
      .replace(/ /g, '-');
    const n = seen.get(slug) ?? 0;
    seen.set(slug, n + 1);
    anchors.add(n ? `${slug}-${n}` : slug);
  }
  return anchors;
}

/** Broken references in `files` (a map of tracked path to text, or null for binary). */
export function check(files) {
  const dirs = new Set(['.']);
  for (const path of files.keys()) {
    for (let d = posix.dirname(path); d !== '.'; d = posix.dirname(d)) dirs.add(d);
  }
  const skipped = (path) =>
    SKIP.some(([p]) => path === p || (p.endsWith('/') && path.startsWith(p)));
  const errors = [];

  for (const [path, text] of files) {
    if (text === null || skipped(path)) continue;
    const links = path.endsWith('.md') ? linksIn(text) : [];

    for (const { target, line } of links) {
      const inRepo = REPO_FILE.test(target);
      if (!inRepo && /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(target)) continue;
      const [file, anchor] = target.replace(REPO_FILE, '/').split('#');
      const base = file.startsWith('/') ? '' : posix.dirname(path);
      const dest = file
        ? posix.normalize(posix.join(base, decodeURIComponent(file).replace(/^\//, ''))).replace(/\/$/, '')
        : path;
      if (!files.has(dest) && !dirs.has(dest)) {
        errors.push(`${path}:${line}: no such file: ${target}`);
      } else if (anchor && dest.endsWith('.md') && !anchorsIn(files.get(dest) ?? '').has(anchor)) {
        errors.push(`${path}:${line}: no such heading: ${target}`);
      }
    }

    text.split('\n').forEach((line, i) => {
      // `(?<![\w./-])`: a path from the top of the repository, not the end of another.
      for (const [name] of line.matchAll(/(?<![\w./-])docs\/[\w./-]+\.md\b/g)) {
        const isLink = links.some((l) => l.line === i + 1 && l.target.includes(name));
        if (!files.has(name) && !isLink) {
          errors.push(`${path}:${i + 1}: no such document: ${name}`);
        }
      }
    });
  }
  return errors;
}

function main() {
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  const root = git('rev-parse', '--show-toplevel').trim();
  const files = new Map();
  for (const path of git('-C', root, 'ls-files', '-z').split('\0').filter(Boolean)) {
    let text = null;
    try {
      const bytes = readFileSync(posix.join(root, path));
      if (!bytes.subarray(0, 8000).includes(0)) text = bytes.toString('utf8');
    } catch (e) {
      if (e.code === 'ENOENT') continue; // deleted, not yet staged
      if (e.code !== 'EISDIR') throw e; // a symlink to a directory
    }
    files.set(path, text);
  }

  const errors = check(files);
  if (errors.length) {
    console.error(`✗ ${errors.length} broken documentation link(s):`);
    for (const e of errors) console.error(`  - ${e}`);
    process.exit(1);
  }
  const docs = [...files.keys()].filter((p) => p.endsWith('.md')).length;
  console.log(`✓ documentation links: all lead somewhere (${docs} Markdown files)`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === realpathSync(process.argv[1])) main();
