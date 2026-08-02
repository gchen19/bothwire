// Stylesheet-level guards for the theme token set (gh #180).
//
// These read styles.css directly rather than going through jsdom, because the
// point is what ships in the file: jsdom doesn't apply stylesheets, so a
// missing token or an illegible colour would sail past every component test.

import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { THEMES } from "../theme";

// `import.meta.url` is an http:// URL under the jsdom environment, so resolve
// from the project root (vitest's cwd) instead.
const CSS = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");

/** Extract the declarations of a top-level rule by its exact selector. */
function block(selector: string): string {
  const start = CSS.indexOf(`${selector} {`);
  if (start === -1) throw new Error(`selector not found: ${selector}`);
  const end = CSS.indexOf("\n}", start);
  return CSS.slice(start, end);
}

function tokens(selector: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of block(selector).matchAll(/^\s*(--[a-z0-9-]+):\s*([^;]+);/gm)) {
    out[m[1]] = m[2].trim();
  }
  return out;
}

const DARK = ":root";
const LIGHT = ':root[data-theme="light"]';

/** Every `:root[data-theme="…"]` override block present in the stylesheet. */
function overrideBlockNames(): string[] {
  return [...CSS.matchAll(/^:root\[data-theme="([a-z0-9-]+)"\] \{/gm)].map(
    (m) => m[1]
  );
}

/** Selector for a named theme. "dark" is the base `:root` block itself. */
function selectorFor(name: string): string {
  return name === "dark" ? DARK : `:root[data-theme="${name}"]`;
}

const ANSI_TOKENS = [
  "--ansi-black",
  "--ansi-red",
  "--ansi-green",
  "--ansi-yellow",
  "--ansi-blue",
  "--ansi-magenta",
  "--ansi-cyan",
  "--ansi-white",
  "--ansi-bright-black",
  "--ansi-bright-red",
  "--ansi-bright-green",
  "--ansi-bright-yellow",
  "--ansi-bright-blue",
  "--ansi-bright-magenta",
  "--ansi-bright-cyan",
  "--ansi-bright-white",
];

function relativeLuminance(hex: string): number {
  const h = hex.replace("#", "");
  const channels = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
  const linear = channels.map((c) =>
    c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  );
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [relativeLuminance(a), relativeLuminance(b)].sort(
    (x, y) => y - x
  );
  return (hi + 0.05) / (lo + 0.05);
}

describe("theme tokens", () => {
  // Without color-scheme the engine keeps painting UA surfaces — scrollbars,
  // <select> popups, focus rings — in the wrong scheme, which is most of what
  // made light mode look broken.
  it("declares color-scheme in both themes", () => {
    expect(block(DARK)).toMatch(/color-scheme:\s*dark/);
    expect(block(LIGHT)).toMatch(/color-scheme:\s*light/);
  });

  it("defines every token in both themes", () => {
    const dark = Object.keys(tokens(DARK)).sort();
    const light = Object.keys(tokens(LIGHT)).sort();
    expect(light).toEqual(dark);
  });

  // gh #181 — the registry is the list of themes the app will actually apply,
  // so every registered theme needs a complete block and every block needs to
  // be registered. Either half missing ships a theme that renders wrong.
  describe("registry ↔ stylesheet", () => {
    it("has a complete token set for every registered theme", () => {
      const base = Object.keys(tokens(DARK)).sort();
      for (const theme of THEMES) {
        const defined = Object.keys(tokens(selectorFor(theme.name))).sort();
        expect(defined, `theme "${theme.name}" token set differs from the base`).toEqual(
          base
        );
      }
    });

    it("registers every theme block that exists in the stylesheet", () => {
      const registered = new Set(THEMES.map((t) => t.name));
      for (const name of overrideBlockNames()) {
        expect(
          registered.has(name),
          `styles.css defines [data-theme="${name}"] but THEMES does not list it`
        ).toBe(true);
      }
    });

    it("declares color-scheme matching each theme's appearance", () => {
      for (const theme of THEMES) {
        expect(
          block(selectorFor(theme.name)),
          `theme "${theme.name}" must declare color-scheme: ${theme.appearance}`
        ).toMatch(new RegExp(`color-scheme:\\s*${theme.appearance}`));
      }
    });

    it("keeps every theme's ANSI palette legible on its own canvas", () => {
      for (const theme of THEMES) {
        const t = tokens(selectorFor(theme.name));
        const bg = t["--terminal-bg"];
        // ANSI black is conventionally near-background on dark themes.
        const exempt =
          theme.appearance === "dark"
            ? new Set(["--ansi-black", "--ansi-bright-black"])
            : new Set<string>();
        const floor = theme.appearance === "light" ? 4.5 : 3;
        for (const token of ANSI_TOKENS) {
          if (exempt.has(token)) continue;
          const ratio = contrast(t[token], bg);
          expect(
            ratio,
            `${theme.name}: ${token} (${t[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
          ).toBeGreaterThanOrEqual(floor);
        }
      }
    });
  });

  it("defines the full ANSI palette in both themes", () => {
    const dark = tokens(DARK);
    const light = tokens(LIGHT);
    for (const token of ANSI_TOKENS) {
      expect(dark[token], `dark is missing ${token}`).toMatch(/^#[0-9a-f]{6}$/i);
      expect(light[token], `light is missing ${token}`).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });

  it("keeps every light ANSI colour legible on the light canvas", () => {
    const light = tokens(LIGHT);
    const bg = light["--terminal-bg"];
    for (const token of ANSI_TOKENS) {
      const ratio = contrast(light[token], bg);
      expect(
        ratio,
        `${token} (${light[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("keeps dark ANSI colours legible, black excepted by convention", () => {
    const dark = tokens(DARK);
    const bg = dark["--terminal-bg"];
    // ANSI black is meant to sit near the background — programs use it as one —
    // so it and its bright pair are deliberately exempt.
    const exempt = new Set(["--ansi-black", "--ansi-bright-black"]);
    for (const token of ANSI_TOKENS) {
      if (exempt.has(token)) continue;
      const ratio = contrast(dark[token], bg);
      expect(
        ratio,
        `${token} (${dark[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
      ).toBeGreaterThanOrEqual(3);
    }
  });

  it("keeps the hex byte palette legible on the pane background", () => {
    for (const [name, selector] of [
      ["dark", DARK],
      ["light", LIGHT],
    ] as const) {
      const t = tokens(selector);
      const bg = t["--surface-1"];
      for (const token of ["--hex-printable", "--hex-control", "--hex-high"]) {
        const ratio = contrast(t[token], bg);
        expect(
          ratio,
          `${name} ${token} (${t[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
        ).toBeGreaterThanOrEqual(3);
      }
    }
  });
});
