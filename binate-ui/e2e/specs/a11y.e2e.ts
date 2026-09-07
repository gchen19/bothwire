// Accessibility checks (gh #245).
//
// Nothing in this project had an opinion about accessibility before this. The
// gh #232 audit found, by reading source, that no splitter carries
// `role="separator"` or is reachable from the keyboard, that toolbar toggles
// never set `aria-pressed`, and that Settings mixes styled and bare native
// checkboxes — and none of it failed anything.
//
// Scope, stated honestly: axe catches the *static* subset — missing roles and
// names, contrast, duplicated ids, landmark structure. It cannot tell you that
// a splitter can't be dragged with the arrow keys, which is the actual defect in
// gh #238. Axe is the floor. The keyboard-reachability test at the bottom is
// here because the floor isn't the ceiling.
//
// The screens mirror visual.e2e.ts, and for the same reason: they are reachable
// without hardware and deterministic enough to gate on.

import assert from "node:assert";
import { browser, $ } from "@wdio/globals";
import AxeBuilder from "@axe-core/webdriverio";

/** Only these fail the build. Minor/moderate are reported, not gated. */
const GATED_IMPACTS = new Set(["serious", "critical"]);

/**
 * Rules deliberately not gated yet, each with the issue that will fix it.
 *
 * A rule lands here only when the fix is real work tracked elsewhere — never to
 * quiet a finding nobody intends to address. An empty entry is the goal state.
 */
const DEFERRED: Record<string, string> = {
  // `select-name` and `label` are FIXED (gh #241/#272) and deliberately absent:
  // the 19 unnamed selects and 3 unnamed inputs now have real `<label for>`
  // associations, and this gate is what holds them in place. Re-adding an entry
  // here to make a red build green would undo the issue.
  // `label-title-only` is gone too: gh #239 moved the log-format and
  // line-ending selects into the toolbar's overflow menu, where they get a real
  // `<label for>` like everything else. That landed first, so this branch no
  // longer needs to defer it.
  // 11 elements under the 4.5:1 floor, mostly one over-faint foreground reused
  // for hints and empty states. themeTokens.test.ts enforces contrast for the 16
  // ANSI colours only, so the chrome was never measured.
  "color-contrast": "gh #273",
};

interface Violation {
  id: string;
  impact?: string | null;
  help: string;
  nodes: { target: unknown[] }[];
}

/** Run axe against the current screen and report what it found. */
async function audit(screen: string): Promise<Violation[]> {
  const results = await new AxeBuilder({ client: browser })
    // Legacy mode runs axe in the top document only, without switching
    // WebDriver contexts to walk frames. tauri-driver's wry target does not
    // expose window handles the way a browser does, so the default path fails
    // outright with "All window handles were removed, causing WebdriverIO to
    // close the session". The app has no iframes, so nothing is lost.
    .setLegacyMode(true)
    // The xterm canvas is a rendering surface, not a document: axe flags its
    // internal helper nodes (the hidden textarea, the accessibility tree xterm
    // maintains itself) in ways the app cannot act on.
    .exclude(".terminal-container")
    .analyze();

  const violations = results.violations as unknown as Violation[];
  for (const v of violations) {
    const deferred = DEFERRED[v.id] ? ` [deferred: ${DEFERRED[v.id]}]` : "";
    console.log(
      `[a11y] ${screen}  ${v.impact ?? "?"}  ${v.id} x${v.nodes.length}${deferred}` +
        `\n        ${v.help}` +
        `\n        e.g. ${JSON.stringify(v.nodes[0]?.target)}`,
    );
  }
  if (violations.length === 0) console.log(`[a11y] ${screen}  clean`);
  return violations;
}

/** Fail on gated impacts that aren't explicitly deferred. */
function assertNoGatedViolations(screen: string, violations: Violation[]) {
  const gated = violations.filter(
    (v) => GATED_IMPACTS.has(v.impact ?? "") && !DEFERRED[v.id],
  );
  assert.strictEqual(
    gated.length,
    0,
    `${screen}: ${gated.length} serious/critical violation(s): ` +
      gated.map((v) => `${v.id} (${v.nodes.length} node(s))`).join(", "),
  );
}

/**
 * Findings per screen, gathered in `before`.
 *
 * The screens are walked once and recorded, rather than audited inside each
 * `it`. A failing assertion would otherwise abort that test before its cleanup
 * ran — leaving a dialog open — and every subsequent screen would fail on
 * navigation rather than on anything it actually found. The first run of this
 * spec did exactly that: three screens "failed" without axe ever seeing them.
 */
const findings = new Map<string, Violation[]>();

async function tap(selector: string) {
  const el = await $(selector);
  await el.waitForClickable({ timeout: 10_000 });
  await el.click();
}

const suite = process.platform === "win32" ? describe.skip : describe;

suite("Binate UI accessibility", () => {
  before(async () => {
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 15_000 });
    await browser.pause(800);

    findings.set("home", await audit("home"));

    await tap('button[title="New Connection"]');
    await browser.pause(500);
    findings.set("connection-dialog", await audit("connection-dialog"));
    await tap("button=Cancel");
    await browser.pause(300);

    await tap('button[title="New Connection"]');
    await tap('[data-testid="tab-modbus"]');
    await tap('[data-testid="connect-btn"]');
    await $('[data-testid="modbus-panel"]').then((el) =>
      el.waitForExist({ timeout: 10_000 }),
    );
    await browser.pause(500);
    findings.set("modbus-panel", await audit("modbus-panel"));

    await tap('[data-testid="settings-open"]');
    await browser.pause(600);
    findings.set("settings", await audit("settings"));
    await tap('[data-testid="settings-close"]');
    await browser.pause(300);

    await tap('[data-testid="modbus-toggle"]');
    await browser.pause(300);
    await tap('button[title="New Connection"]');
    await tap('[data-testid="tab-serial"]');
    await browser.pause(300);
    // Index 5, its own port — the registry lives in scripts/e2e.sh. Ports are
    // exclusive, so sharing an index doesn't merely interleave: it makes the
    // other spec's connect fail outright. This spec originally took 4, which
    // gh #235's pane-overflow spec claimed in the meantime.
    const port = (process.env.BINATE_E2E_PORTS || "").split(",").filter(Boolean)[5];
    if (port) {
      const sel = await $('[data-testid="serial-port-select"]');
      await sel.waitForExist({ timeout: 10_000 });
      await sel.selectByAttribute("value", port);
    }
    await tap('[data-testid="connect-btn"]');
    const hexToggle = await $('[data-testid="hex-view-toggle"]');
    await hexToggle.waitForClickable({ timeout: 15_000 });
    await tap('[data-testid="hex-view-toggle"]');
    await tap('[data-testid="decoder-toggle"]');
    await browser.pause(600);
    findings.set("session-hex-decoder", await audit("session-hex-decoder"));
  });

  for (const screen of [
    "home",
    "connection-dialog",
    "modbus-panel",
    "settings",
    "session-hex-decoder",
  ]) {
    it(`${screen} has no un-deferred serious or critical violations`, () => {
      const v = findings.get(screen);
      assert.ok(v, `${screen} was never audited — navigation failed in before()`);
      assertNoGatedViolations(screen, v);
    });
  }

  // Not something axe can answer, and expected to fail until gh #238 lands:
  // `ResizableSplitter` and the two hand-rolled copies in App.tsx bind
  // `onMouseDown` and nothing else, so every pane boundary is mouse-only and
  // invisible to assistive tech. Un-skip this as part of that fix — it asserts
  // exactly the shape the fix should take.
  it.skip("pane splitters are exposed to assistive tech and the keyboard", async () => {
    const splitters = await $$('[role="separator"]');
    assert.ok(
      splitters.length > 0,
      'no element exposes role="separator" (gh #238)',
    );
    for (const sp of splitters) {
      const tabindex = await sp.getAttribute("tabindex");
      assert.ok(
        tabindex !== null && tabindex !== "-1",
        "a separator is not focusable, so it cannot be resized from the keyboard",
      );
    }
  });
});
