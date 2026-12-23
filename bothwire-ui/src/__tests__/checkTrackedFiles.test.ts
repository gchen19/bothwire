// The gh #283 guard, tested against throwaway repos rather than this one.
//
// Asserting only "this checkout is clean" would pass just as happily if the
// script silently found nothing, which is precisely the failure mode that let
// a machine-specific symlink sit on `main` for six merges. So each case builds
// a real git repo, commits the exact shape that got through, and checks the
// script rejects it.

import { describe, it, expect, afterEach } from "vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const SCRIPT = resolve(__dirname, "../../scripts/check-tracked-files.mjs");

const dirs: string[] = [];
afterEach(() => {
  // Own the cleanup here rather than at the end of each test: an assertion that
  // throws would skip a trailing rm, and that is how TMPDIR fills up.
  while (dirs.length) rmSync(dirs.pop()!, { recursive: true, force: true });
});

/**
 * Add a symlink to the index directly, via plumbing.
 *
 * Not the filesystem call plus `git add`: creating a symlink on Windows needs
 * Developer Mode or elevation, and the Windows CI runner has neither — the
 * first version of this test died there with `EPERM: operation not permitted`.
 * Going through `hash-object` and `update-index --cacheinfo` also exercises the
 * thing that actually matters, since the guard reads the **index** rather than
 * the working tree; that is the whole reason `.gitignore` could not fix #283.
 */
function addSymlinkToIndex(dir: string, name: string, target: string) {
  const oid = execFileSync("git", ["-C", dir, "hash-object", "-w", "--stdin"], {
    encoding: "utf8",
    input: target,
  }).trim();
  execFileSync("git", [
    "-C",
    dir,
    "update-index",
    "--add",
    "--cacheinfo",
    `120000,${oid},${name}`,
  ]);
}

function newRepo(): string {
  const dir = mkdtempSync(join(tmpdir(), "bothwire-hygiene-"));
  dirs.push(dir);
  const git = (...args: string[]) => execFileSync("git", ["-C", dir, ...args], { encoding: "utf8" });
  git("init", "-q");
  git("config", "user.email", "test@example.com");
  git("config", "user.name", "test");
  writeFileSync(join(dir, "README.md"), "# fixture\n");
  git("add", "README.md");
  git("commit", "-qm", "init");
  return dir;
}

/** Run the guard inside `dir`; returns the exit code and combined output. */
function check(dir: string): { code: number; out: string } {
  try {
    const out = execFileSync(process.execPath, [SCRIPT], { cwd: dir, encoding: "utf8", stdio: "pipe" });
    return { code: 0, out };
  } catch (e) {
    const err = e as { status: number; stdout: string; stderr: string };
    return { code: err.status, out: `${err.stdout}${err.stderr}` };
  }
}

describe("check-tracked-files", () => {
  it("passes on a repo with nothing generated tracked", () => {
    const { code, out } = check(newRepo());
    expect(code).toBe(0);
    expect(out).toMatch(/repo hygiene/);
  });

  it("rejects a symlink whose target is an absolute path — the gh #283 shape", () => {
    const dir = newRepo();
    // What #257 committed: node_modules pointing at one machine's checkout.
    addSymlinkToIndex(dir, "link", "/home/someone/Bothwire/bothwire-ui/node_modules");
    const { code, out } = check(dir);
    expect(code).toBe(1);
    expect(out).toMatch(/absolute path/);
    expect(out).toMatch(/git rm --cached "link"/);
  });

  it("allows a relative symlink — those resolve on every clone", () => {
    const dir = newRepo();
    addSymlinkToIndex(dir, "readme-link", "README.md");
    expect(check(dir).code).toBe(0);
  });

  it("rejects an ordinary file tracked under a generated directory", () => {
    const dir = newRepo();
    mkdirSync(join(dir, "pkg", "node_modules", "left-pad"), { recursive: true });
    writeFileSync(join(dir, "pkg", "node_modules", "left-pad", "index.js"), "\n");
    execFileSync("git", ["-C", dir, "add", "-f", "pkg/node_modules/left-pad/index.js"]);
    const { code, out } = check(dir);
    expect(code).toBe(1);
    expect(out).toMatch(/generated directory/);
  });

  it("does not fire on a path that merely contains the word", () => {
    // `dist/` is forbidden; `distribution.md` and `redistribute/` are not.
    const dir = newRepo();
    mkdirSync(join(dir, "redistribute"), { recursive: true });
    writeFileSync(join(dir, "redistribute", "notes.md"), "\n");
    writeFileSync(join(dir, "distribution.md"), "\n");
    execFileSync("git", ["-C", dir, "add", "redistribute/notes.md", "distribution.md"]);
    expect(check(dir).code).toBe(0);
  });

  it("finds the repo root from a subdirectory", () => {
    const dir = newRepo();
    mkdirSync(join(dir, "sub"), { recursive: true });
    addSymlinkToIndex(dir, "link", "/nowhere");
    expect(check(join(dir, "sub")).code).toBe(1);
  });
});
