// ESLint configuration (gh #248).
//
// `bothwire-ui` had no linter of any kind — no ESLint, Prettier, Stylelint or
// Biome — with `tsc --strict` as the only static check across 16.5k lines.
//
// This is deliberately a small, chosen rule set rather than a stock preset. A
// preset dumped on an existing codebase produces hundreds of findings, gets
// bulk-disabled, and then gates nothing. Every rule enabled as an *error* below
// is one this codebase has actually been bitten by; the rest are warnings, which
// report without blocking.
//
// Prettier is deliberately absent. It is the change most likely to touch every
// file for the least behavioural benefit, and it would destroy `git blame` for
// the whole frontend. If wanted, it should be its own decision with its own
// blame-ignore commit.

import js from "@eslint/js";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";
import jsxA11y from "eslint-plugin-jsx-a11y";
import globals from "globals";


/**
 * Re-severity a rule set to "warn", preserving each rule's *state and options*.
 *
 * Mapping every key to "warn" is wrong and quietly makes the config stricter:
 * a recommended set turns some rules deliberately **off**, and rewriting those
 * to "warn" switches them on. Doing exactly that here took the report from 96
 * problems to 215.
 */
function downgrade(rules) {
  return Object.fromEntries(
    Object.entries(rules).map(([rule, value]) => {
      const [severity, ...options] = Array.isArray(value) ? value : [value];
      if (severity === "off" || severity === 0) return [rule, "off"];
      return [rule, options.length ? ["warn", ...options] : "warn"];
    }),
  );
}

export default tseslint.config(
  {
    // Build output, deps, and the Rust tree. `dist/` is generated; linting it
    // reports on code nobody wrote.
    ignores: [
      "dist/**",
      "node_modules/**",
      "src-tauri/**",
      "e2e/visual/**",
      "coverage/**",
    ],
  },

  js.configs.recommended,
  ...tseslint.configs.recommended,

  {
    files: ["src/**/*.{ts,tsx}", "e2e/**/*.ts"],
    languageOptions: {
      globals: { ...globals.browser, ...globals.node },
    },
    plugins: {
      "react-hooks": reactHooks,
      "jsx-a11y": jsxA11y,
    },
    rules: {
      // ── Hooks ────────────────────────────────────────────────────────────
      // The settings-clobbering in gh #193 and the ref-juggling in
      // useKeyboardShortcuts are both dependency-array shaped. Warn rather than
      // error: several existing effects deliberately omit deps and say so in a
      // comment, and mass-"fixing" those would change behaviour.
      "react-hooks/exhaustive-deps": "warn",
      "react-hooks/rules-of-hooks": "error",

      // ── Accessibility ────────────────────────────────────────────────────
      // Catches statically what gh #245's axe suite catches at runtime, but
      // before the branch is pushed. The two overlap on purpose: axe sees the
      // rendered tree (and found 24 unnamed controls), these see the source —
      // and `label-has-associated-control` here is literally gh #272 seen from
      // the other side.
      //
      // Downgraded to warnings: there are 37 existing violations, nearly all
      // click handlers on non-interactive elements (sidebar rows, tab strip,
      // dialog backdrops). Fixing those is real UI work with real regression
      // risk, tracked separately — doing it inside a "add a linter" change
      // would bury it. Warnings keep them visible; the issue makes them
      // someone's job.
      ...downgrade(jsxA11y.flatConfigs.recommended.rules),

      // ── Genuine-bug rules, as errors ─────────────────────────────────────
      // `invoke("log_start", { path, format })` against a Rust fn taking
      // `timestamped` was rejected before the body ran, so the Log button did
      // nothing on every platform for as long as the hook existed (gh #265).
      // Nothing caught it because the failure only reached console.error. These
      // are the rules that catch that shape of mistake.
      "no-unused-vars": "off", // superseded by the TS rule below
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
      "no-empty": ["error", { allowEmptyCatch: true }],

      // Explicit `any` is used deliberately in a few event payloads where the
      // Tauri side is untyped. Warn so new ones are visible without blocking.
      "@typescript-eslint/no-explicit-any": "warn",
    },
  },

  {
    // Build/CI helper scripts run under Node, not the webview.
    files: ["scripts/**/*.{js,mjs,cjs}", "*.config.{js,mjs,ts}"],
    languageOptions: { globals: globals.node },
  },

  {
    // The e2e specs carry 18 `/* eslint-disable no-console */` directives
    // written for a linter that was never installed — console output is how a
    // spec reports. `no-console` is not enabled here, which makes those
    // directives "unused"; reporting that would be 18 warnings telling us to
    // delete comments that become correct again the moment anyone turns the
    // rule on. Leave them be.
    files: ["e2e/**/*.ts"],
    linterOptions: { reportUnusedDisableDirectives: "off" },
  },

  {
    // Tests reach for globals and loose types by design.
    files: ["src/__tests__/**/*.{ts,tsx}", "e2e/**/*.ts"],
    rules: {
      "@typescript-eslint/no-explicit-any": "off",
    },
  },
);
