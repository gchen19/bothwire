// No #! line: tests import this file, and Vite cannot strip one that ends in CRLF.
//
// Old-name check: Bothwire was called Binate until gh #368, and this fails when
// that name comes back in a tracked path or file.
//
// What may still say it is listed below, each entry with its reason: whole
// files in PATHS, and parts of lines in LINES. A line passes only when nothing
// is left of the old name once the allowed parts are taken out, so naming a
// runner on a line does not excuse a stale command beside it.
//
// Usage: node scripts/check-old-name.mjs     (any directory of the repository)

import { execFileSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** Exempt files and directories (a directory ends in `/`). */
export const PATHS = [
  ['legacy/', 'the retired Swift app and CLI, frozen under their old names'],
  ['docs/Upgrading.md', 'tells people who used the old name how to move'],
  ['bothwire-ui/src-tauri/src/upgrade.rs', 'copies the settings of an old install'],
  ['bothwire-ui/src-tauri/tests/upgrade.rs', 'tests of that copy'],
  ['scripts/find-old-install.sh', 'finds what an old install left behind'],
  ['bothwire-ui/scripts/check-old-name.mjs', 'this check'],
  ['bothwire-ui/src/__tests__/checkOldName.test.ts', "this check's tests"],
];

const CI_FILES = [
  '.github/workflows/',
  'bothwire-ui/scripts/',
  'bothwire-ui/e2e/wdio.conf.ts',
  'scripts/set-runner-interactive.ps1',
];

/** Allowed parts of lines: [files, text, reason]. `''` means every file. */
export const LINES = [
  [
    CI_FILES,
    /\bbinate-(?:mac|win(?:-build|-e2e|-smoke)?)\b|\[self-hosted, binate\]|--labels binate\b/g,
    'labels the self-hosted runners are registered with',
  ],
  [
    CI_FILES,
    /`binate` (?:runner|label)\b|labelled `binate`|Linux runner\*\* \(`binate`\)|'binate' runner\b|(?:one Linux|self-hosted) 'binate'/g,
    "prose about the Linux runner's label",
  ],
  [
    CI_FILES,
    /\bwindows-runner\b|\bwindows-runner-3\b|\bactions\.runner\.gchen19-Binate\b|\bactions-runner-[Bb]inate\b|\bBinate E2E Runner\b/g,
    'names, service, task and directories on the runner machines, which are not being reconfigured',
  ],
  [['.github/workflows/'], /C:\\cargo-target\\binate\b/g, 'build directory on the Windows runners'],
  [[''], /\bgchen19\/Binate(?:#|\/(?:issues|pull)\/)\d+/g, 'issue and pull request references'],
  [[''], /\blegacy\/swift\/[\w./-]+/g, 'paths into the frozen Swift code'],
  [
    ['.github/workflows/build.yml', 'scripts/install-cli.sh'],
    /\bBinateCLI\b/g,
    'the retired Swift CLI',
  ],
  [
    ['CHANGELOG.md', 'README.md', 'docs/README.md', 'docs/Install.md'],
    /\bUpgrading from Binate\b|\bUsed the program as Binate\?|^- Binate is now Bothwire\.|\bcopies your Binate settings\b|If a `binate` folder from an older version\b/g,
    'upgrade notes',
  ],
  [
    ['scripts/test-install.sh'],
    /\bold binate\b|\bold binate-mcp\b|\/_?binate(?:\.1|\.fish|-mcp)?(?=[\\"$ ])|"binate-mcp"|\bCLAUDE_HAS=binate\b|\bmcp remove binate\b|"Binate"|Left over from Binate/g,
    'an old install, made for the test of the installers',
  ],
];

const OLD_NAME = /binate/i;
const covers = (prefix, path) =>
  prefix === '' || path === prefix || (prefix.endsWith('/') && path.startsWith(prefix));
const exempt = (path) => PATHS.some(([prefix]) => covers(prefix, path));

/** The old name is in `path` itself. */
export const pathHasOldName = (path) => OLD_NAME.test(path) && !exempt(path);

/** The old name is on this line of `path`, outside every allowed part. */
export function lineHasOldName(path, line) {
  if (exempt(path)) return false;
  const rest = LINES.filter(([files]) => files.some((f) => covers(f, path))).reduce(
    (text, [, allowed]) => text.replace(allowed, ' '),
    line
  );
  return OLD_NAME.test(rest);
}

function main() {
  const git = (...args) =>
    execFileSync('git', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  const root = git('rev-parse', '--show-toplevel').trim();
  const paths = git('-C', root, 'ls-files', '-z').split('\0').filter(Boolean);
  const errors = paths.filter(pathHasOldName).map((p) => `${p}: the path itself`);

  let hits = '';
  try {
    // -I: text files only. -z: a NUL after the path, which may hold a colon.
    hits = git('-C', root, 'grep', '-nIiz', '-e', 'binate');
  } catch (e) {
    if (e.status !== 1) throw e; // 1 is "no match"
  }
  for (const hit of hits.split('\n').filter(Boolean)) {
    const [path, number, ...text] = hit.split('\0');
    const line = text.join('\0');
    if (lineHasOldName(path, line)) errors.push(`${path}:${number}: ${line.trim().slice(0, 160)}`);
  }

  if (errors.length) {
    console.error(`✗ the old name is back in ${errors.length} place(s). Write Bothwire (bothwire, BOTHWIRE_*):`);
    for (const e of errors) console.error(`  - ${e}`);
    console.error('If a line must keep it, add it with a reason to bothwire-ui/scripts/check-old-name.mjs.');
    process.exit(1);
  }
  console.log(`✓ old name: none outside the allowlist (${paths.length} tracked files)`);
}

// Real paths: run through a symlink, a plain comparison would skip the check and pass.
if (process.argv[1] && fileURLToPath(import.meta.url) === realpathSync(process.argv[1])) main();
