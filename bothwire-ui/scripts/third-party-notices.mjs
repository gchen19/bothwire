// No #! line: tests import this file, and Vite cannot strip one that ends in CRLF.
//
// Third-party notices for everything a Bothwire release ships (gh #365).
//
//   npm run notices          rewrite THIRD-PARTY-NOTICES.txt at the repo root
//   npm run notices:check    fail if it is out of date, or if a dependency has
//                            a licence outside ALLOWED (CI runs this)
//
// Reads the resolved graph, not a hand-kept list: `cargo metadata --locked`
// for every target a release is built for, and the non-dev packages of
// package-lock.json. Build scripts, dev-dependencies and the npm toolchain are
// left out because they are not in the shipped files. Licence texts come from
// the packages themselves, so they carry the authors' own copyright lines.
//
// The output holds no date and no Bothwire version: it changes only when a
// dependency does. Needs cargo and an installed node_modules.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ui = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(ui, "..");
const OUTPUT = join(root, "THIRD-PARTY-NOTICES.txt");

/** Every target release.yml builds. */
const TARGETS = [
  "x86_64-unknown-linux-gnu",
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-pc-windows-msvc",
];

/**
 * Licences that may be shipped, most preferred first: a package offering a
 * choice is taken under the earliest one whose text it includes. Adding an
 * entry is a licensing decision, not a build fix.
 */
export const ALLOWED = [
  "MIT",
  "Apache-2.0",
  "BSD-3-Clause",
  "BSD-2-Clause",
  "ISC",
  "Zlib",
  "Unicode-3.0",
  "MPL-2.0", // file-level copyleft; fine unmodified, with its source linked
  "MIT-0",
  "0BSD",
  "CC0-1.0",
  "Unlicense",
  "Apache-2.0 WITH LLVM-exception",
];

/** Shipped code that no package manager lists. */
const EXTRA = [
  {
    name: "Rust standard library",
    version: "",
    license: "MIT OR Apache-2.0",
    source: "https://github.com/rust-lang/rust",
    authors: ["The Rust Project Contributors"],
    texts: [],
  },
  {
    // Statically linked on Windows through webview2-com-sys, whose own licence
    // covers only the bindings.
    name: "Microsoft WebView2 loader",
    version: "",
    license: "BSD-3-Clause",
    source: "https://www.nuget.org/packages/Microsoft.Web.WebView2",
    authors: ["Microsoft Corporation"],
    texts: [
      `Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`,
    ],
  },
];

const MIT_BODY = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;

const BSD3_BODY = `Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

const byCodePoint = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

// ── SPDX expressions ────────────────────────────────────────────────────────

/** Parse an SPDX expression; Cargo's old `MIT/Apache-2.0` means OR. */
export function parseSpdx(expression) {
  const tokens = expression.replace(/\//g, " OR ").match(/\(|\)|[^\s()]+/g) ?? [];
  let i = 0;
  const atom = () => {
    if (tokens[i] === "(") {
      i++;
      const inner = or();
      if (tokens[i++] !== ")") throw new Error(`unbalanced parentheses in "${expression}"`);
      return inner;
    }
    let id = tokens[i++];
    if (!id || /^(OR|AND|WITH|\))$/.test(id)) throw new Error(`cannot parse licence "${expression}"`);
    if (tokens[i] === "WITH") {
      id += ` WITH ${tokens[i + 1]}`;
      i += 2;
    }
    return id;
  };
  const and = () => {
    const all = [atom()];
    while (tokens[i] === "AND") {
      i++;
      all.push(atom());
    }
    return all.length > 1 ? { all } : all[0];
  };
  const or = () => {
    const any = [and()];
    while (tokens[i] === "OR") {
      i++;
      any.push(and());
    }
    return any.length > 1 ? { any } : any[0];
  };
  const tree = or();
  if (i !== tokens.length) throw new Error(`cannot parse licence "${expression}"`);
  return tree;
}

/**
 * The licences to take a package under, or null when none of its choices is
 * allowed. `available` holds the ids whose text the package includes.
 */
export function electLicences(expression, available = new Set()) {
  const walk = (node) => {
    if (typeof node === "string") return ALLOWED.includes(node) ? [node] : null;
    if (node.all) {
      const parts = node.all.map(walk);
      return parts.includes(null) ? null : [...new Set(parts.flat())];
    }
    const cost = (ids) => [
      ids.filter((id) => !available.has(id)).length,
      Math.max(...ids.map((id) => ALLOWED.indexOf(id))),
    ];
    return (
      node.any
        .map(walk)
        .filter(Boolean)
        .sort((a, b) => cost(a)[0] - cost(b)[0] || cost(a)[1] - cost(b)[1])[0] ?? null
    );
  };
  return walk(parseSpdx(expression));
}

// ── Licence texts ───────────────────────────────────────────────────────────

/** Which licences a file's text grants. Looks for operative wording, so a file
 * that only names a licence ("dual-licensed under MIT and Apache") is empty. */
export function identifyText(text) {
  const t = text.toLowerCase().replace(/\s+/g, " ");
  const ids = new Set();
  const has = (s) => t.includes(s);
  if (has("terms and conditions for use, reproduction, and distribution")) {
    ids.add(has("llvm exceptions to the apache") ? "Apache-2.0 WITH LLVM-exception" : "Apache-2.0");
  }
  if (has("mozilla public license") && has("covered software")) ids.add("MPL-2.0");
  if (has("gnu general public license") && has("terms and conditions")) ids.add("GPL");
  if (has("unicode license v3")) ids.add("Unicode-3.0");
  if (has("free of charge, to any person obtaining a copy of this software and associated")) {
    ids.add(has("permission notice") ? "MIT" : "MIT-0");
  }
  if (/permission to use, copy, modify,? and(\/or)? distribute this software/.test(t)) {
    ids.add(has("appear in all copies") ? "ISC" : "0BSD");
  }
  if (has("redistribution and use in source and binary forms")) {
    ids.add(has("neither the name") || has("may not be used to endorse") ? "BSD-3-Clause" : "BSD-2-Clause");
  }
  if (has("altered source versions must be plainly marked")) ids.add("Zlib");
  if (has("this is free and unencumbered software")) ids.add("Unlicense");
  if (has("cc0 1.0 universal")) ids.add("CC0-1.0");
  return ids;
}

const LICENCE_FILE = /^(un)?licen[sc]e|^copying|^copyright|^notices?(\.|$)/i;
const NOTICE_FILE = /^copyright|^notices?(\.|$)|third-party/i;

function licenceFiles(dir) {
  return readdirSync(dir)
    .filter((f) => LICENCE_FILE.test(f) && !f.endsWith(".spdx") && statSync(join(dir, f)).isFile())
    .sort(byCodePoint)
    .map((f) => ({ name: f, text: tidy(readFileSync(join(dir, f), "utf8")) }))
    // A crate packaged with a dangling symlink holds "../LICENSE" as its text.
    .filter((f) => f.text && !/^\S*$/.test(f.text));
}

const tidy = (text) =>
  text
    .replace(/^\uFEFF/, "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t\f]+$/gm, "")
    .replace(/\n{3,}/g, "\n\n")
    .replace(/^\n+|\n+$/g, "");

function standardText(id, pkg) {
  const authors = pkg.authors.map((a) => a.replace(/\s*<[^>]*>/, "").trim()).filter(Boolean);
  const holder = `Copyright (c) ${authors.join(", ") || `the ${pkg.name} authors`}`;
  if (id === "MIT") return `${holder}\n\n${MIT_BODY}`;
  if (id === "BSD-3-Clause") return `${holder}\n\n${BSD3_BODY}`;
  if (id === "Apache-2.0") return tidy(readFileSync(join(root, "LICENSE"), "utf8"));
  return null; // borrowed from another package below, or an error
}

// ── The shipped graph ───────────────────────────────────────────────────────

function cargoPackages() {
  const found = new Map();
  for (const target of TARGETS) {
    const meta = JSON.parse(
      execFileSync(
        "cargo",
        ["metadata", "--locked", "--format-version", "1", "--filter-platform", target],
        { cwd: join(ui, "src-tauri"), encoding: "utf8", maxBuffer: 256 * 1024 * 1024, stdio: ["ignore", "pipe", "inherit"] },
      ),
    );
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    const packages = new Map(meta.packages.map((p) => [p.id, p]));
    const queue = [meta.resolve.root];
    const seen = new Set(queue);
    while (queue.length) {
      for (const dep of nodes.get(queue.pop()).deps) {
        // kind null is a normal dependency; "dev" and "build" are not shipped.
        if (seen.has(dep.pkg) || !dep.dep_kinds.some((k) => k.kind === null)) continue;
        seen.add(dep.pkg);
        queue.push(dep.pkg);
        const p = packages.get(dep.pkg);
        found.set(dep.pkg, {
          name: p.name,
          version: p.version,
          license: p.license,
          authors: p.authors,
          source: `https://crates.io/crates/${p.name}/${p.version}`,
          files: licenceFiles(dirname(p.manifest_path)),
        });
      }
    }
  }
  return [...found.values()];
}

function npmPackages() {
  const lock = JSON.parse(readFileSync(join(ui, "package-lock.json"), "utf8"));
  return Object.entries(lock.packages)
    .filter(([path, p]) => path && !p.dev && !p.devOptional)
    .map(([path, p]) => {
      const dir = join(ui, path);
      if (!existsSync(join(dir, "package.json"))) throw new Error(`${path} is not installed: run npm ci`);
      const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
      if (pkg.version !== p.version) {
        throw new Error(`${path} is ${pkg.version}, package-lock.json says ${p.version}: run npm ci`);
      }
      const author = typeof pkg.author === "string" ? pkg.author : pkg.author?.name;
      return {
        name: pkg.name,
        version: pkg.version,
        license: pkg.license,
        authors: author ? [author] : [],
        source: `https://www.npmjs.com/package/${pkg.name}/v/${pkg.version}`,
        files: licenceFiles(dir),
      };
    });
}

// ── Assembly ────────────────────────────────────────────────────────────────

/**
 * Render the notices for `packages` ({name, version, license, authors, source,
 * files:[{name,text}]}). Throws one error naming every package whose licence is
 * missing, unparsable or not allowed.
 */
export function render(packages) {
  const problems = [];
  const entries = [];
  const borrowed = new Map(); // id -> a package's copy of a licence with no names in it
  for (const pkg of packages) {
    for (const f of pkg.files) {
      for (const id of identifyText(f.text)) {
        if (id === "MPL-2.0" && !borrowed.has(id)) borrowed.set(id, f.text);
      }
    }
  }
  for (const pkg of packages) {
    const label = `${pkg.name} ${pkg.version}`.trim();
    if (!pkg.license) {
      problems.push(`${label}: declares no licence`);
      continue;
    }
    const licences = new Map(pkg.files.map((f) => [f, identifyText(f.text)]));
    let elected;
    try {
      elected = electLicences(pkg.license, new Set([...licences.values()].flatMap((s) => [...s])));
    } catch (e) {
      problems.push(`${label}: ${e.message}`);
      continue;
    }
    if (!elected) {
      problems.push(`${label}: licence "${pkg.license}" is not allowed`);
      continue;
    }
    const texts = [];
    let standard = false;
    for (const id of elected) {
      const own = pkg.files.filter((f) => licences.get(f).has(id));
      if (own.length) texts.push(...own.map((f) => f.text));
      else {
        const text = standardText(id, pkg) ?? borrowed.get(id);
        if (!text) problems.push(`${label}: includes no ${id} text, and there is no standard one here`);
        else texts.push(text);
        standard = true;
      }
    }
    // Notices always, and a file that only points at a licence when that is
    // where the package keeps its copyright line.
    const notice = (f) => NOTICE_FILE.test(f.name) || (standard && !licences.get(f).size);
    texts.push(...pkg.files.filter(notice).map((f) => f.text));
    entries.push({ label, pkg, elected, standard, texts: [...new Set(texts)] });
  }
  if (problems.length) throw new Error(problems.join("\n"));

  entries.sort((a, b) => byCodePoint(a.label, b.label));
  const texts = new Map(); // whitespace-insensitive text -> { text, users }
  for (const e of entries) {
    for (const text of e.texts) {
      const key = text.replace(/\s+/g, " ");
      if (!texts.has(key)) texts.set(key, { text, users: [] });
      texts.get(key).users.push(e.label);
    }
  }

  const rule = "=".repeat(78);
  const out = [
    "THIRD-PARTY NOTICES FOR BOTHWIRE",
    "",
    "Bothwire is licensed under the Apache License 2.0 (see LICENSE). The binaries",
    "also contain the third-party software listed here, each under its own licence.",
    "Not every package is in every platform's build. All of it is used unmodified;",
    "the source of each package is at the address beside it.",
    "",
    "Generated by bothwire-ui/scripts/third-party-notices.mjs. Do not edit.",
    "",
    rule,
    "PACKAGES",
    rule,
    "",
  ];
  for (const e of entries) {
    const declared = e.elected.join(" AND ") === e.pkg.license ? "" : ` (declared: ${e.pkg.license})`;
    out.push(e.label, `    Licence: ${e.elected.join(" AND ")}${declared}`, `    Source:  ${e.pkg.source}`);
    if (e.standard) out.push("    The package includes no copy of this licence; the standard text is used.");
  }
  out.push("", rule, "LICENCE TEXTS AND NOTICES", rule);
  for (const { text, users } of texts.values()) {
    out.push("", "-".repeat(78), "Applies to:", ...users.map((u) => `  ${u}`), "-".repeat(78), "", text);
  }
  return out.join("\n") + "\n";
}

function main() {
  const args = process.argv.slice(2);
  if (args.some((a) => a !== "--check")) {
    console.error("usage: third-party-notices.mjs [--check]");
    process.exit(2);
  }
  let text;
  try {
    const extra = EXTRA.map((e) => ({ ...e, files: e.texts.map((t) => ({ name: "LICENSE", text: t })) }));
    text = render([...cargoPackages(), ...npmPackages(), ...extra]);
  } catch (e) {
    console.error(`✗ third-party notices:\n${e.message.replace(/^/gm, "  ")}`);
    process.exit(1);
  }
  const count = text.match(/^ {4}Licence: /gm).length;
  if (!args.includes("--check")) {
    writeFileSync(OUTPUT, text);
    console.log(`wrote THIRD-PARTY-NOTICES.txt: ${count} packages`);
    return;
  }
  const committed = existsSync(OUTPUT) ? readFileSync(OUTPUT, "utf8").replace(/\r\n/g, "\n") : "";
  if (committed !== text) {
    console.error(
      "✗ THIRD-PARTY-NOTICES.txt does not match the current dependencies.\n" +
        "  Run `npm run notices` in bothwire-ui/ and commit the result.",
    );
    process.exit(1);
  }
  console.log(`✓ THIRD-PARTY-NOTICES.txt is current: ${count} packages, all under allowed licences`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main();
