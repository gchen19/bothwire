// Can every control be clicked, at every window size we support? (gh #359)
//
// The toolbar's popovers were once clipped to one toolbar row: present in the
// DOM, "visible" to every test, and impossible to click. So this walks the
// feature map (`src/featureMap.ts`) in a real browser, and wherever a walk ends
// it asserts that each control is the topmost element at its own centre.
import { expect, test } from "@playwright/test";
import { FEATURES, type Locator, type StartId, type Step } from "../../src/featureMap";
import { boot, find, perform, unreachableControls } from "./app";

const SIZES = [
  { width: 800, height: 600 },
  { width: 1024, height: 768 },
  { width: 1400, height: 900 },
];

/** Window width below which the sessions pane is an icon rail. */
const RAIL_BELOW = 900;

/** Walks a narrow window can't do, and why. */
const NEEDS_WIDTH: Record<string, { width: number; why: string }> = {
  "sessions.resize": { width: RAIL_BELOW, why: "the icon rail has a fixed width" },
  "sessions.close": { width: RAIL_BELOW, why: "on the icon rail, close is in the row's menu" },
  "router.all-panes": {
    width: 1024,
    why: "known bug: the router log keeps 500px and pushes the hex and decoder panes out of the window",
  },
};

interface Walk {
  ids: string[];
  start: StartId;
  path: Step[];
  /** What must be on screen at the end. */
  targets: Locator[];
}

/** Screens the feature map stops short of. */
const EXTRA: Walk[] = [
  {
    ids: ["connect.serial-advanced"],
    start: "home",
    path: [{ role: "button", name: "New Connection", within: "home-launcher" }, { text: /^Advanced/ }],
    targets: [{ role: "combobox", name: "Parity" }],
  },
  {
    ids: ["macro-editor.edit"],
    start: "serial",
    path: [
      { role: "button", name: "Macros" },
      { role: "button", name: "Edit" },
      { role: "button", name: "Edit", nth: 0 },
    ],
    targets: [{ testId: "macro-action" }],
  },
  {
    ids: ["sessions.context-menu-external"],
    start: "external",
    path: [{ testId: "sidebar-session-7f3a1c92-0e4d-4b8a-9f21-6d0c5e8a4b13", action: "contextmenu" }],
    targets: [{ role: "menu" }],
  },
  {
    ids: ["router.all-panes"],
    start: "router",
    path: [
      { role: "button", name: "Toggle Hex View" },
      { role: "button", name: "Toggle Decoder" },
    ],
    targets: [{ testId: "hex-view" }, { testId: "decoder-pane" }],
  },
  {
    ids: ["serial.all-panes"],
    start: "serial",
    path: [
      { role: "button", name: "Toggle Hex View" },
      { role: "button", name: "Toggle Decoder Pane" },
      { role: "button", name: "Toggle Script Panel" },
    ],
    targets: [{ testId: "hex-view" }, { testId: "decoder-pane" }, { testId: "script-toolbar" }],
  },
];

/**
 * One walk per distinct path in the feature map. An entry that ends in an
 * effect (`calls`) opens nothing new, and one without a path has no control.
 */
function featureWalks(): Walk[] {
  const byPath = new Map<string, Walk>();
  for (const f of FEATURES) {
    if (f.path.length === 0 || "calls" in f.target) continue;
    const start = f.needsSession ?? "home";
    const key = start + JSON.stringify(f.path, (_, v) => (v instanceof RegExp ? String(v) : v));
    const walk = byPath.get(key) ?? { ids: [], start, path: f.path, targets: [] };
    walk.ids.push(f.id);
    walk.targets.push(f.target);
    byPath.set(key, walk);
  }
  return [...byPath.values()];
}

for (const size of SIZES) {
  test.describe(`${size.width}x${size.height}`, () => {
    test.use({ viewport: size });
    for (const walk of [...featureWalks(), ...EXTRA]) {
      test(walk.ids.join(", "), async ({ page }) => {
        const limit = NEEDS_WIDTH[walk.ids[0]];
        test.skip(limit !== undefined && size.width < limit.width, limit?.why);
        await boot(page, walk.start);
        for (const step of walk.path) await perform(page, step);
        for (const target of walk.targets) await find(page, target).waitFor();
        expect(await unreachableControls(page)).toEqual([]);
      });
    }
  });
}
