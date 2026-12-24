// scripts/check-workflows.mjs against throwaway repositories. Each case is a way
// a workflow could reach a machine or a right it must not have; only checking
// that this checkout passes would also pass if the script looked at nothing.

import { afterEach, describe, expect, it } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const SCRIPT = resolve(__dirname, "../../scripts/check-workflows.mjs");
const SHA = "0123456789abcdef0123456789abcdef01234567";

const dirs: string[] = [];
afterEach(() => {
  while (dirs.length) rmSync(dirs.pop()!, { recursive: true, force: true });
});

function check(workflow: string, name = "build.yml") {
  const dir = mkdtempSync(join(tmpdir(), "bothwire-workflows-"));
  dirs.push(dir);
  execFileSync("git", ["init", "-q", dir]);
  mkdirSync(join(dir, ".github", "workflows"), { recursive: true });
  writeFileSync(join(dir, ".github", "workflows", name), workflow);
  const run = spawnSync(process.execPath, [SCRIPT], { cwd: dir, encoding: "utf8" });
  return { code: run.status, out: run.stdout + run.stderr };
}

const workflow = (parts: { on?: string; permissions?: string; runsOn?: string; step?: string } = {}) =>
  [
    `on: ${parts.on ?? "pull_request"}`,
    parts.permissions ?? "permissions:\n  contents: read",
    "jobs:",
    "  test:",
    parts.runsOn ?? "    runs-on: ubuntu-24.04 # not -latest",
    "    steps:",
    parts.step ?? `      - uses: actions/checkout@${SHA} # v7.0.1`,
    "",
  ].join("\n");

describe("check-workflows", () => {
  it("passes a hosted, pinned, read-only workflow", () => {
    expect(check(workflow())).toMatchObject({ code: 0 });
  });

  it("passes this repository", () => {
    const run = spawnSync(process.execPath, [SCRIPT], { cwd: __dirname, encoding: "utf8" });
    expect(run.stderr).toBe("");
    expect(run.status).toBe(0);
  });

  it.each([
    ["a self-hosted list", "    runs-on: [self-hosted, linux]"],
    ["a custom label", "    runs-on: my-machine"],
    ["a list on the next lines", "    runs-on:\n      - self-hosted"],
    ["a runner group", "    runs-on:\n      group: mine"],
    ["an expression", "    runs-on: ${{ matrix.os }}"],
    ["a moving image", "    runs-on: ubuntu-latest"],
    ["a quoted key", '    "runs-on": my-machine'],
    ["flow style", "    { runs-on: my-machine }"],
  ])("rejects %s in runs-on", (_, runsOn) => {
    expect(check(workflow({ runsOn }))).toMatchObject({ code: 1 });
  });

  it.each([
    ["a tag", "      - uses: actions/checkout@v7"],
    ["a branch", "      - uses: some/action@main"],
    ["a commit without its version", `      - uses: some/action@${SHA}`],
    ["a workflow from elsewhere", `    uses: some/repo/.github/workflows/x.yml@${SHA} # v1`],
    ["flow style", "      - { uses: some/action@main }"],
  ])("rejects an action pinned to %s", (_, step) => {
    expect(check(workflow({ step }))).toMatchObject({ code: 1 });
  });

  it.each(["pull_request_target", "[push, workflow_run]"])("rejects the trigger %s", (on) => {
    expect(check(workflow({ on }))).toMatchObject({ code: 1 });
  });

  it.each(["", "permissions: write-all", "permissions:\n  contents: write"])(
    "rejects top-level permissions %j",
    (permissions) => {
      expect(check(workflow({ permissions }))).toMatchObject({ code: 1 });
    }
  );

  it.each([
    ["a secret", "      - run: echo ${{ secrets.TOKEN }}"],
    ["every secret", "      - run: echo ${{ toJSON(secrets) }}"],
    ["write access for a job", "    permissions:\n      contents: write"],
    ["write access in flow style", "    permissions: { contents: write }"],
  ])("rejects %s outside the release workflow", (_, step) => {
    expect(check(workflow({ step }))).toMatchObject({ code: 1 });
    expect(check(workflow({ step }), "release.yml")).toMatchObject({ code: 0 });
  });

  it.each([
    ["a pull request's title", "      - run: echo ${{ github.event.pull_request.title }}"],
    ["a title written with spaces", "      - run: echo ${{ github . event . issue.title }}"],
    ["the whole event", "      - run: echo '${{ toJSON(github.event) }}'"],
    ["everything about the run", "      - run: echo '${{ toJSON(github) }}'"],
    ["a branch name", "      - run: echo ${{ github.head_ref }}"],
    ["a local action it does not read", "      - uses: ./tools/action"],
  ])("rejects %s", (_, step) => {
    expect(check(workflow({ step }))).toMatchObject({ code: 1 });
  });

  it("allows the kind of event", () => {
    const step = "      - run: echo ${{ github.event_name }}";
    expect(check(workflow({ step }))).toMatchObject({ code: 0 });
  });

  it("rejects a cache in the release workflow only", () => {
    const step = `      - uses: actions/cache@${SHA} # v6.1.0`;
    expect(check(workflow({ step }), "release.yml")).toMatchObject({ code: 1 });
    expect(check(workflow({ step }))).toMatchObject({ code: 0 });
  });
});
