// The gh #368 guard. A clean checkout proves nothing about it, so these feed it
// the lines it has to reject, next to the ones it has to let through.

import { describe, it, expect, afterEach } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
// @ts-expect-error -- plain JavaScript, no declarations
import { lineHasOldName, pathHasOldName, LINES, PATHS } from "../../scripts/check-old-name.mjs";

const SCRIPT = resolve(__dirname, "../../scripts/check-old-name.mjs");

const dirs: string[] = [];
afterEach(() => {
  while (dirs.length) rmSync(dirs.pop()!, { recursive: true, force: true });
});

/** Run the check in a new repository that tracks `files`. */
function check(files: Record<string, string>): { code: number | null; out: string } {
  const dir = mkdtempSync(join(tmpdir(), "bothwire-old-name-"));
  dirs.push(dir);
  const git = (...args: string[]) => execFileSync("git", ["-C", dir, ...args]);
  git("init", "-q");
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  }
  git("add", "-A");
  const { status, stdout, stderr } = spawnSync(process.execPath, [SCRIPT], {
    cwd: dir,
    encoding: "utf8",
  });
  return { code: status, out: stdout + stderr };
}

describe("check-old-name", () => {
  it("rejects the old name in any casing, in new code", () => {
    for (const line of [
      'println!("Binate is not running");',
      'std::env::var("BINATE_SOCKET_DIR")',
      'new Event("binate-theme")',
      "use binate_ui_lib;",
      "window.binateMock.list()",
    ]) {
      expect(lineHasOldName("bothwire-ui/src/App.tsx", line), line).toBe(true);
    }
    expect(lineHasOldName("bothwire-ui/src/App.tsx", 'new Event("bothwire-theme")')).toBe(false);
  });

  it("allows a runner label, but not a stale name on the same line", () => {
    const wf = ".github/workflows/build.yml";
    expect(lineHasOldName(wf, "    runs-on: [self-hosted, binate]")).toBe(false);
    expect(lineHasOldName(wf, "    runs-on: [self-hosted, windows, binate-win-e2e]")).toBe(false);
    expect(lineHasOldName(wf, "  run: cargo build --bin binate # on binate-mac")).toBe(true);
    // Release assets, which only start like a label.
    expect(lineHasOldName(wf, "  cp binate-windows-x86_64.exe binate-macos-universal dist/")).toBe(true);
    // A label means nothing in the app's source.
    expect(lineHasOldName("bothwire-ui/src/App.tsx", '"binate-mac"')).toBe(true);
  });

  it("allows issue links and paths into the frozen code, not the old repository address", () => {
    expect(lineHasOldName("docs/x.md", "[#24](https://github.com/gchen19/Binate/issues/24)")).toBe(false);
    expect(lineHasOldName("bothwire-ui/src/a.ts", "// legacy/swift/Binate/Models/Macro.swift")).toBe(false);
    expect(lineHasOldName("docs/x.md", "git clone https://github.com/gchen19/Binate.git")).toBe(true);
  });

  it("checks the names of files too", () => {
    expect(pathHasOldName("python/binate/client.py")).toBe(true);
    expect(pathHasOldName("legacy/swift/Binate/Models/Macro.swift")).toBe(false);
    expect(pathHasOldName("docs/legacy/Binate.md")).toBe(true);
  });

  it("gives every exception a reason", () => {
    for (const [, why] of PATHS) expect(why).toMatch(/\w+ \w+/);
    for (const [, , why] of LINES) expect(why).toMatch(/\w+ \w+/);
  });

  it("fails naming the file and line, and passes once they are fixed", () => {
    const bad = check({
      "legacy/a.txt": "Binate\n",
      "docs/a.md": "fine\nrun binate ports\n",
      "logo/binate.svg": "<svg/>\n",
    });
    expect(bad.code).toBe(1);
    expect(bad.out).toContain("docs/a.md:2: run binate ports");
    expect(bad.out).toContain("logo/binate.svg: the path itself");
    expect(bad.out).toContain("2 place(s)");

    const good = check({ "legacy/a.txt": "Binate\n", "docs/a.md": "run bothwire ports\n" });
    expect(good.out).toContain("✓ old name");
    expect(good.code).toBe(0);
  });
});
