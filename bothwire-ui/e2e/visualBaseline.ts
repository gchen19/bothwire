// Shared location + naming of the committed visual-regression baselines, plus
// the switch that makes `UPDATE_VISUAL_BASELINE=1` actually update them.
//
// Why this exists (gh #200). `autoSaveBaseline` — the only knob the harness set
// — writes a baseline solely when one is *absent*
// (`@wdio/image-comparison-core/dist/methods/images.js`, `checkBaselineImageExists`:
// it takes the write branch only if `!checkIfImageExists(baselineFilePath)`).
// With the 18 PNGs committed — i.e. every real case where you want to
// regenerate — the service compared against them instead and wrote nothing, with
// no error and no warning. The documented one-liner reproduced the exact
// mismatches it was meant to clear.
//
// The library does have a real update path, just not an options-object one: it
// checks `process.argv` for `--update-visual-baseline` (`helpers/utils.js`,
// `updateVisualBaseline()`) and, when set, re-runs `checkBaselineImageExists`
// with `updateBaseline: true` — which skips the exists-check entirely and
// unconditionally `writeFileSync`s the fresh capture over the old baseline.
//
// So rather than deleting PNGs behind the service's back, `enableBaselineUpdates()`
// turns the env var into the flag the library already honours. That keeps the
// scope exactly right for free: only tags a run actually captures get rewritten,
// so a `--spec`, `--mochaOpts.grep`, or `.only` subset leaves every other
// baseline untouched.
import { resolve } from "node:path";

/** Committed baseline PNGs (`e2e/visual/baseline/`). */
export const BASELINE_FOLDER = resolve(__dirname, "visual", "baseline");

/**
 * Baseline filename format handed to the visual service — machine-independent
 * on purpose, so committed baselines match on any runner.
 */
export const BASELINE_IMAGE_NAME_FORMAT = "{tag}-{width}x{height}";

/** True when the run was asked to regenerate baselines rather than compare. */
export const updatingBaselines = process.env.UPDATE_VISUAL_BASELINE === "1";

/** The argv flag `@wdio/image-comparison-core` looks for. */
const UPDATE_FLAG = "--update-visual-baseline";

/**
 * Translate UPDATE_VISUAL_BASELINE=1 into the argv flag that forces an
 * overwrite. Call from wdio.conf.ts at module scope: the config file is
 * imported by each **worker** process (`@wdio/runner` builds its own
 * `ConfigParser(configFile, args)` per run), which is the same process that
 * later evaluates `updateVisualBaseline()` at capture time — so mutating argv
 * here is what that check sees.
 *
 * Idempotent, and a no-op unless the env var is set. Returns whether updates
 * are on, so the caller can announce it.
 */
export function enableBaselineUpdates(): boolean {
  if (updatingBaselines && !process.argv.includes(UPDATE_FLAG)) {
    process.argv.push(UPDATE_FLAG);
  }
  return updatingBaselines;
}
