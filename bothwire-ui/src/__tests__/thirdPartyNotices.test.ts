// The licence gate and notices generator (gh #365), on made-up packages: CI
// runs the generator against the real graph, but a real graph that is all
// clean cannot show that a bad licence would be caught.

import { describe, it, expect } from "vitest";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
// @ts-expect-error -- plain JavaScript, no declarations
import { electLicences, identifyText, parseSpdx, render } from "../../scripts/third-party-notices.mjs";

const ROOT = resolve(__dirname, "../../..");

const MIT = (who: string) =>
  `Copyright (c) ${who}\n\nPermission is hereby granted, free of charge, to any person obtaining a copy ` +
  "of this software and associated documentation files, subject to the following conditions: " +
  "The above copyright notice and this permission notice shall be included in all copies.";
const GPL = "GNU GENERAL PUBLIC LICENSE Version 3 TERMS AND CONDITIONS";

const pkg = (name: string, license: string | null, files: { name: string; text: string }[] = []) => ({
  name,
  version: "1.0.0",
  license,
  authors: [`${name} author <someone@example.com>`],
  source: `https://example.com/${name}`,
  files,
});

describe("licence election", () => {
  it("reads SPDX expressions, including Cargo's old slash form", () => {
    expect(parseSpdx("(MIT OR Apache-2.0) AND Unicode-3.0")).toEqual({
      all: [{ any: ["MIT", "Apache-2.0"] }, "Unicode-3.0"],
    });
    expect(electLicences("MIT/Apache-2.0")).toEqual(["MIT"]);
    expect(electLicences("Apache-2.0 WITH LLVM-exception")).toEqual(["Apache-2.0 WITH LLVM-exception"]);
    expect(() => parseSpdx("MIT OR")).toThrow(/cannot parse/);
  });

  it("takes the permissive side of a dual licence and refuses copyleft alone", () => {
    expect(electLicences("GPL-3.0/MIT")).toEqual(["MIT"]);
    expect(electLicences("GPL-3.0-only")).toBeNull();
    expect(electLicences("MIT AND LGPL-2.1")).toBeNull();
  });

  it("prefers the choice whose text the package includes", () => {
    expect(electLicences("MIT OR Apache-2.0", new Set(["Apache-2.0"]))).toEqual(["Apache-2.0"]);
  });
});

describe("licence texts", () => {
  it("is not fooled by a file that only names its licences", () => {
    expect([...identifyText(MIT("A"))]).toEqual(["MIT"]);
    expect([...identifyText("Licensed under the Apache License, Version 2.0 or the MIT license.")]).toEqual([]);
  });
});

describe("notices", () => {
  it("names every package it refuses", () => {
    expect(() =>
      render([
        pkg("good", "MIT", [{ name: "LICENSE", text: MIT("Good") }]),
        pkg("copyleft", "AGPL-3.0", [{ name: "LICENSE", text: GPL }]),
        pkg("silent", null),
      ]),
    ).toThrow(/copyleft 1\.0\.0: licence "AGPL-3\.0" is not allowed\nsilent 1\.0\.0: declares no licence/);
  });

  it("lists each text once, with everyone it applies to, and leaves out the one not taken", () => {
    const out = render([
      pkg("b", "MIT", [{ name: "LICENSE", text: MIT("Shared") }]),
      pkg("a", "GPL-3.0 OR MIT", [
        { name: "LICENSE-GPL", text: GPL },
        { name: "LICENSE-MIT", text: MIT("Shared") },
      ]),
    ]);
    expect(out.match(/Copyright \(c\) Shared/g)).toHaveLength(1);
    expect(out).toContain("Applies to:\n  a 1.0.0\n  b 1.0.0\n");
    expect(out).not.toContain("GNU GENERAL");
  });

  it("falls back to the standard text with the authors' names but not their addresses", () => {
    const out = render([pkg("bare", "MIT", [{ name: "COPYING", text: "Copyright 2020 Bare. MIT licensed." }])]);
    expect(out).toContain("Copyright (c) bare author\n\nPermission is hereby granted");
    expect(out).toContain("Copyright 2020 Bare. MIT licensed.");
    expect(out).not.toContain("someone@example.com");
  });
});

describe("what ships", () => {
  it("puts the licence, NOTICE and third-party notices in every installer", () => {
    const conf = JSON.parse(readFileSync(resolve(ROOT, "bothwire-ui/src-tauri/tauri.conf.json"), "utf8"));
    const wanted = ["LICENSE", "NOTICE", "THIRD-PARTY-NOTICES.txt"];
    expect(Object.values(conf.bundle.resources)).toEqual(expect.arrayContaining(wanted));
    for (const f of wanted) expect(existsSync(resolve(ROOT, f)), f).toBe(true);
  });

  it("declares Apache-2.0 in every manifest", () => {
    const read = (f: string) => readFileSync(resolve(ROOT, f), "utf8");
    expect(JSON.parse(read("bothwire-ui/package.json")).license).toBe("Apache-2.0");
    expect(JSON.parse(read("bothwire-ui/package-lock.json")).packages[""].license).toBe("Apache-2.0");
    expect(read("bothwire-ui/src-tauri/Cargo.toml")).toMatch(/^license = "Apache-2.0"$/m);
    expect(read("python/pyproject.toml")).toMatch(/^license = "Apache-2.0"$/m);
  });
});
