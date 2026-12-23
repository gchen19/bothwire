// The documentation link check. Running it here, on this checkout, is what makes
// a broken link fail CI; the other tests feed it links it has to reject.

import { describe, it, expect } from "vitest";
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
// @ts-expect-error -- plain JavaScript, no declarations
import { anchorsIn, check, linksIn, SKIP } from "../../scripts/check-doc-links.mjs";

const SCRIPT = resolve(__dirname, "../../scripts/check-doc-links.mjs");
const run = (files: Record<string, string>): string[] => check(new Map(Object.entries(files)));

describe("check-doc-links", () => {
  it("finds no broken link in this repository", () => {
    const { status, stdout, stderr } = spawnSync(process.execPath, [SCRIPT], { encoding: "utf8" });
    expect(stdout + stderr).toMatch(/^✓/);
    expect(status).toBe(0);
  });

  it("follows links relative to the file they are in", () => {
    const files = { "docs/dev/a.md": "x", "README.md": "[a](docs/dev/a.md) [dir](docs/)" };
    expect(run(files)).toEqual([]);
    expect(run({ ...files, "docs/b.md": "\n[a](a.md)" })).toEqual(["docs/b.md:2: no such file: a.md"]);
    expect(run({ ...files, "docs/b.md": "[r](../README.md) [a](dev/a.md)" })).toEqual([]);
  });

  it("checks images, HTML and named links", () => {
    expect(run({ "a.md": '![i](i.png)\n<img src="j.png">\n[n]: k.md' })).toHaveLength(3);
  });

  it("checks headings the way GitHub names them", () => {
    const doc = "# One: `two` & three\n## Same\n## Same\n```\n# not a heading\n```";
    expect([...anchorsIn(doc)]).toEqual(["one-two--three", "same", "same-1"]);
    expect(run({ "a.md": `${doc}\n[x](#same-1) [y](#not-a-heading)` })).toEqual([
      "a.md:7: no such heading: #not-a-heading",
    ]);
  });

  it("leaves other sites and code alone, but checks links to this repository's files", () => {
    const text = "[s](https://example.com/x.md) [m](mailto:a@b.c) `[c](no.md)`\n```\n[c](no.md)\n```";
    expect(run({ "a.md": text })).toEqual([]);
    const own = "[o](https://github.com/gchen19/bothwire/blob/main/gone.md)";
    expect(run({ "a.md": own })).toHaveLength(1);
    expect(linksIn("[a](b.md \"title\")")).toEqual([{ target: "b.md", line: 1 }]);
  });

  it("checks documents named in code", () => {
    expect(run({ "src/a.rs": "// see docs/gone.md §2" })).toEqual([
      "src/a.rs:1: no such document: docs/gone.md",
    ]);
    expect(run({ "src/a.rs": "// see docs/a.md, other/docs/gone.md", "docs/a.md": "" })).toEqual([]);
  });

  it("gives every exception a reason", () => {
    for (const [, why] of SKIP) expect(why).toMatch(/\w+ \w+/);
  });
});
