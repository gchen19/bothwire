// Reachability, keyboard, way-back and depth checks for the feature map
// (gh #324). See `src/featureMap.ts` for the map itself and
// `docs/dev/FeatureMap.md` for what it found.
//
// Every entry is walked against the browser dev-mode mocks (`devMocks.ts`) —
// the same fixtures `npm run dev` paints — with xterm stubbed out the way
// App.test.tsx does it:
//
//  - **pointer**: click each step by role + accessible name; the target must
//    appear, then Escape or the entry's visible back control must return to the
//    screen the walk started from.
//  - **keyboard**: reach each step with Tab (and the arrow keys inside a
//    roving-focus tablist or menu) and operate it with Enter, Space, the native
//    <select>, or the step's `keys` for a pointer gesture. A step it can't
//    reach fails the test unless the entry carries a `keyboardGap` naming the
//    finding — and a `keyboardGap` on an entry it *can* walk fails too.
//  - **shortcut**: an entry's shortcut, pressed from the start screen, reaches
//    the same target.
//
// After the run a depth report is printed: steps per feature, key presses, and
// the flags the issue asks for (>3 steps from home, mouse-only, shortcut-only),
// plus which keyboard walks Tab past the terminal (F25).
// It is a report; the gates are each entry's `maxSteps` and the walks.

import { describe, it, expect, vi, beforeEach, beforeAll, afterEach, afterAll } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen, waitFor, within, act, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

// setup.ts stubs @tauri-apps/api/core and /event for component tests. This
// suite runs against the dev-mode IPC mock instead, which needs the real
// modules underneath it — the same override devMocks.test.ts uses.
vi.mock("@tauri-apps/api/core", async () => vi.importActual("@tauri-apps/api/core"));
vi.mock("@tauri-apps/api/event", async () => vi.importActual("@tauri-apps/api/event"));

const termHolder = vi.hoisted(() => ({ current: null as null | { clear: { mock: { calls: unknown[] } } } }));

vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    options: Record<string, unknown> = {};
    open = vi.fn();
    loadAddon = vi.fn();
    onData = vi.fn();
    onTitleChange = vi.fn();
    parser = { registerOscHandler: vi.fn() };
    onResize = vi.fn();
    write = vi.fn();
    writeln = vi.fn();
    dispose = vi.fn();
    clear = vi.fn();
    reset = vi.fn();
    focus = vi.fn();
    cols = 80;
    rows = 24;
    constructor(opts?: Record<string, unknown>) {
      this.options = opts || {};
      termHolder.current = this;
    }
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
  },
}));

import { open, save } from "@tauri-apps/plugin-dialog";
import { emit } from "@tauri-apps/api/event";
import App from "../App";
import { installDevMocks, __testing } from "../devMocks";
import { __setPlatformForTests } from "../platform";
import { __resetSettingsSync } from "../settingsSync";
import { KEY_ACTIONS, platformDefaultKeybindings } from "../keybindings";
import {
  FEATURES,
  FINDINGS,
  START_STATES,
  UNMAPPED_SHORTCUTS,
  type FeatureEntry,
  type FindingId,
  type Locator,
  type StartId,
  type Step,
  type Target,
} from "../featureMap";

type User = ReturnType<typeof userEvent.setup>;
type InvokeFn = (cmd: string, args?: Record<string, unknown>, opts?: unknown) => Promise<unknown>;

/** Tab presses allowed per step before a control counts as unreachable. */
const MAX_TABS = 250;

// ── The mock layer ────────────────────────────────────────────────────────────

/** Every command the app invoked, in order — what `calls:` targets read. */
const callLog: string[] = [];

/**
 * Commands the dev fixtures don't answer usefully, answered here rather than
 * in devMocks.ts because they are only needed to *complete* a walk (a connect
 * has to hand back a session id). The browser loop doesn't need them.
 */
const OVERRIDES: Record<string, () => unknown> = {
  connect: () => "mock-serial-new",
  connect_ssh: () => "mock-ssh-new",
  connect_shell: () => "mock-shell-new",
  router_traffic: () => [],
  modbus_server_get_registers: () => [],
  external_session_activity: () => ({ entries: [] }),
};

// close_session mutates the fixture's session list in place; put it back.
const { FIXTURES } = __testing;
const PRISTINE = structuredClone(
  Object.fromEntries(Object.entries(FIXTURES).map(([k, f]) => [k, f.sessions])),
);

function internals(): { invoke: InvokeFn } {
  return (window as unknown as { __TAURI_INTERNALS__: { invoke: InvokeFn } }).__TAURI_INTERNALS__;
}

/** Render the app at a start state, exactly as `?fixture=` would boot it. */
async function boot(id: StartId): Promise<User> {
  const start = START_STATES[id];
  localStorage.clear();
  localStorage.setItem("bothwire-dev-fixture", start.fixture);
  installDevMocks();

  const devInvoke = internals().invoke;
  if (start.settings) {
    const current = (await devInvoke("get_settings", {})) as Record<string, unknown>;
    await devInvoke("update_settings", { newSettings: { ...current, ...start.settings } });
  }
  // A start state with its own session list owns it for the whole walk, so a
  // close has to edit that list (and announce it) rather than the fixture's.
  let sessions = start.sessions ? [...start.sessions] : null;
  internals().invoke = async (cmd, args, opts) => {
    callLog.push(cmd);
    if (sessions && cmd === "list_sessions") return sessions;
    if (sessions && cmd === "close_session") {
      sessions = sessions.filter((s) => s.id !== args?.sessionId);
      void emit("sessions-changed", sessions);
      return null;
    }
    const override = OVERRIDES[cmd];
    if (override) return override();
    return devInvoke(cmd, args, opts);
  };

  const user = userEvent.setup();
  render(<App />);
  // Let the mount effects (settings, sessions, ports) land before anyone
  // clicks: a click into the half-loaded launcher races its own re-render.
  await settle(100);
  for (const step of start.setup ?? []) await perform(user, step, "pointer");
  await locate(start.marker, `start screen "${id}"`);
  return user;
}

// ── Finding things ────────────────────────────────────────────────────────────

function shown(el: Element): boolean {
  for (let n: Element | null = el; n; n = n.parentElement) {
    const style = window.getComputedStyle(n);
    if (style.display === "none" || style.visibility === "hidden" || (n as HTMLElement).hidden) {
      return false;
    }
  }
  return true;
}

function describeLocator(l: Locator): string {
  const base = l.testId
    ? `[data-testid="${l.testId}"]`
    : l.text
      ? `text ${String(l.text)}`
      : `${l.role} ${typeof l.name === "string" ? `"${l.name}"` : String(l.name ?? "")}`;
  return `${base}${l.nth ? ` #${l.nth}` : ""}${l.within ? ` in ${l.within}` : ""}`;
}

function findAll(l: Locator): HTMLElement[] {
  let scope: HTMLElement = document.body;
  if (l.within) {
    const container = screen.queryAllByTestId(l.within).filter(shown)[0];
    if (!container) return [];
    scope = container;
  }
  const q = within(scope);
  let els: HTMLElement[];
  if (l.testId) els = q.queryAllByTestId(l.testId);
  else if (l.text) els = q.queryAllByText(l.text);
  else {
    els = q.queryAllByRole(l.role!, {
      name: l.name,
      ...(l.pressed !== undefined ? { pressed: l.pressed } : {}),
      ...(l.selected !== undefined ? { selected: l.selected } : {}),
    });
  }
  return els.filter(shown);
}

function find(l: Locator): HTMLElement | null {
  return findAll(l)[l.nth ?? 0] ?? null;
}

async function locate(l: Locator, what = describeLocator(l)): Promise<HTMLElement> {
  let el: HTMLElement | null = null;
  await waitFor(
    () => {
      el = find(l);
      if (!el) throw new Error(`not found: ${what}`);
    },
    { timeout: 3000 },
  );
  return el!;
}

/** Let effects and promise chains run without asserting anything. */
async function settle(ms = 30) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

// ── Doing things ──────────────────────────────────────────────────────────────

class KeyboardGapError extends Error {}

async function chooseOption(user: User, el: HTMLElement, value: string) {
  await waitFor(() => {
    const opts = Array.from((el as HTMLSelectElement).options).map((o) => o.value);
    if (!opts.includes(value)) throw new Error(`option ${value} not offered`);
  });
  await user.selectOptions(el, value);
}

/**
 * Set when a keyboard walk Tabs forward from before the terminal to after it.
 * The xterm stub has nothing focusable, so the walk goes straight past; the
 * real terminal keeps Tab for the device and would stop it there (F25).
 */
let crossedTerminal = false;

function crossesTerminal(from: Element | null, to: Element | null): boolean {
  const term = document.querySelector('[data-testid="terminal-container"]');
  if (!term || !from || !to || from === document.body) return false;
  const pos = (el: Element) => term.compareDocumentPosition(el);
  const before = (pos(from) & Node.DOCUMENT_POSITION_PRECEDING) !== 0;
  const after = (pos(to) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0 && !term.contains(to);
  return before && after;
}

/** Tab forward until `el` has focus. Returns the number of presses. */
async function tabTo(user: User, el: HTMLElement, what: string): Promise<number> {
  // Tab only ever lands on focusable, enabled elements; don't spend 250
  // presses proving that a clickable div is not one.
  if (!isFocusableControl(el)) throw new KeyboardGapError(`${what} is not focusable, so Tab can't reach it`);
  for (let presses = 0; presses <= MAX_TABS; presses++) {
    if (document.activeElement === el) return presses;
    const from = document.activeElement;
    await user.tab();
    if (crossesTerminal(from, document.activeElement)) crossedTerminal = true;
  }
  throw new KeyboardGapError(`Tab never reached ${what} in ${MAX_TABS} presses`);
}

/** The tablist or menu `el` roves within, when it is not a Tab stop itself. */
function rovingGroup(el: HTMLElement): HTMLElement | null {
  if (el.tabIndex >= 0) return null;
  if (!el.matches('[role="tab"], [role="menuitem"]')) return null;
  return el.closest<HTMLElement>('[role="tablist"], [role="menu"]');
}

/**
 * Roving focus (gh #322): Tab to the group's one stop unless focus is already
 * inside it, then arrow keys to `el`. Returns the presses, arrows included.
 */
async function arrowTo(user: User, el: HTMLElement, group: HTMLElement, what: string): Promise<number> {
  const items = Array.from(group.querySelectorAll<HTMLElement>('[role="tab"], [role="menuitem"]')).filter(
    (i) => !(i as HTMLButtonElement).disabled,
  );
  const kind = group.getAttribute("role")!;
  let presses = 0;
  if (!group.contains(document.activeElement)) {
    const stop = items.find((i) => i.tabIndex >= 0);
    if (!stop) throw new KeyboardGapError(`the ${kind} holding ${what} has no Tab stop`);
    presses += await tabTo(user, stop, `the ${kind} holding ${what}`);
  }
  const vertical = kind === "menu" || group.getAttribute("aria-orientation") === "vertical";
  const key = vertical ? "{ArrowDown}" : "{ArrowRight}";
  for (let i = 0; i <= items.length; i++) {
    if (document.activeElement === el) return presses;
    await user.keyboard(key);
    presses++;
  }
  throw new KeyboardGapError(`the arrow keys never reached ${what} in its ${kind}`);
}

/** Give `el` focus from the keyboard. Returns the presses it took. */
async function reach(user: User, el: HTMLElement, what: string): Promise<number> {
  if (document.activeElement === el) return 0;
  const group = rovingGroup(el);
  return group ? arrowTo(user, el, group, what) : tabTo(user, el, what);
}

/** Perform one step. In keyboard mode, returns the Tab presses it took. */
async function perform(user: User, step: Step, mode: "pointer" | "keyboard"): Promise<number> {
  const what = describeLocator(step);
  const el = await locate(step, what);
  const action = step.action ?? "click";

  if (mode === "pointer") {
    if (action === "click") await user.click(el);
    else if (action === "select") await chooseOption(user, el, step.value!);
    else if (action === "type") await user.type(el, step.value!);
    else if (action === "contextmenu") await user.pointer({ keys: "[MouseRight]", target: el });
    else if (action === "dblclick") await user.dblClick(el);
    // "focus": a pointer user drags it; existing and being shown is the check.
    return 0;
  }

  if (action === "contextmenu" || action === "dblclick") {
    if (!step.keys) throw new KeyboardGapError(`${what} needs a ${action}, and the step names no keys for it`);
    const presses = await reach(user, el, what);
    await user.keyboard(step.keys);
    return presses;
  }
  const presses = await reach(user, el, what);
  if (action === "select") await chooseOption(user, el, step.value!);
  else if (action === "type") await user.keyboard(step.value!);
  else if (action === "click") {
    await user.keyboard(el.getAttribute("type") === "checkbox" ? " " : "{Enter}");
  }
  return presses;
}

function pressShortcut(actionId: string) {
  const combo = platformDefaultKeybindings()[actionId];
  if (!combo) throw new Error(`${actionId} has no default binding`);
  const parts = combo.split("+");
  const key = parts.pop()!;
  fireEvent.keyDown(document.activeElement ?? document.body, {
    key: key.length === 1 ? key.toLowerCase() : key,
    metaKey: parts.includes("Cmd"),
    ctrlKey: parts.includes("Ctrl"),
    altKey: parts.includes("Alt"),
    shiftKey: parts.includes("Shift"),
  });
}

// ── Reaching and leaving ──────────────────────────────────────────────────────

function effectCount(spec: string): number {
  if (spec.startsWith("invoke:")) return callLog.filter((c) => c === spec.slice(7)).length;
  if (spec === "dialog:open") return vi.mocked(open).mock.calls.length;
  if (spec === "dialog:save") return vi.mocked(save).mock.calls.length;
  if (spec === "terminal:clear") return termHolder.current?.clear.mock.calls.length ?? 0;
  throw new Error(`unknown effect ${spec}`);
}

function isEffect(t: Target): t is { calls: string } {
  return "calls" in t;
}

/** Snapshot taken before the step that should produce the target. */
function mark(t: Target): number {
  return isEffect(t) ? effectCount(t.calls) : 0;
}

async function reached(t: Target, before: number): Promise<HTMLElement | null> {
  if (isEffect(t)) {
    await waitFor(() => expect(effectCount(t.calls), `${t.calls} never fired`).toBeGreaterThan(before), {
      timeout: 3000,
    });
    return null;
  }
  return locate(t);
}

async function walk(user: User, entry: FeatureEntry, mode: "pointer" | "keyboard") {
  let presses = 0;
  let before = mark(entry.target);
  for (const step of entry.path) {
    before = mark(entry.target);
    presses += await perform(user, step, mode);
  }
  const el = await reached(entry.target, before);
  // A control that appears but can't be focused is a keyboard dead end.
  if (mode === "keyboard" && el && isFocusableControl(el)) {
    presses += await reach(user, el, describeLocator(entry.target as Locator));
  }
  return presses;
}

function isFocusableControl(el: HTMLElement): boolean {
  if ((el as HTMLButtonElement).disabled) return false;
  return el.matches("button, input, select, textarea, [tabindex]:not([tabindex='-1'])");
}

type WayBack = "Esc" | "control" | "same screen" | "root" | "on arrival";

/** From the target, Escape or a visible back control returns to the start. */
async function wayBack(
  user: User,
  entry: FeatureEntry,
  startId: StartId,
  onStartScreen = false,
): Promise<WayBack> {
  const landing = entry.returnsTo ?? START_STATES[startId].marker;
  if (entry.oneWay) {
    await locate(landing, `landing for one-way ${entry.id}`);
    return "root";
  }
  // An effect, or a control that was on the start screen all along (a
  // splitter, the Modbus Read button): nothing was opened, so nothing to leave.
  if (isEffect(entry.target) || onStartScreen) {
    await locate(landing, `start screen after ${entry.id}`);
    return "same screen";
  }
  if (entry.path.length === 0 && !entry.shortcut) return "on arrival";

  const target = entry.target;
  const backAtStart = () => find(target) === null && find(landing) !== null;

  await user.keyboard("{Escape}");
  await settle();
  if (backAtStart()) return "Esc";

  if (!entry.back) {
    throw new Error(
      `${entry.id}: Escape left ${describeLocator(target)} on screen and the entry names no back control`,
    );
  }
  for (const step of entry.back) await perform(user, step, "pointer");
  await waitFor(() => {
    expect(find(target), `${describeLocator(target)} still on screen after going back`).toBeNull();
    expect(find(landing), `did not return to ${describeLocator(landing)}`).not.toBeNull();
  });
  return "control";
}

// ── The report ────────────────────────────────────────────────────────────────

interface Row {
  steps: number;
  fromHome: number | null;
  tabs?: number | "gap";
  way?: WayBack;
  shortcutOk?: boolean;
  flags: Set<string>;
}

const rows = new Map<string, Row>();

const TERMINAL_FLAG = "Tab past terminal (F25)";

function row(entry: FeatureEntry): Row {
  let r = rows.get(entry.id);
  if (!r) {
    const fromHome = START_STATES[entry.needsSession ?? "home"].fromHome;
    r = {
      steps: entry.path.length,
      fromHome: fromHome === null ? null : fromHome + entry.path.length,
      flags: new Set(),
    };
    if ((r.fromHome ?? entry.path.length) > 3) r.flags.add(">3 steps");
    if (entry.path.length === 0 && entry.mouseGap) r.flags.add("shortcut-only");
    if (entry.unreachable) r.flags.add("UNREACHABLE");
    rows.set(entry.id, r);
  }
  return r;
}

function printReport() {
  const pad = (s: string, n: number) => (s.length >= n ? s : s + " ".repeat(n - s.length));
  const lines = [
    "",
    "Feature map depth report (gh #324)",
    "",
    `${pad("feature", 26)} ${pad("start", 9)} ${pad("steps", 5)} ${pad("home", 4)} ${pad("keys", 5)} ${pad("shortcut", 16)} ${pad("way back", 11)} flags`,
    "-".repeat(110),
  ];
  for (const entry of FEATURES) {
    const r = row(entry);
    const combo = entry.shortcut ? platformDefaultKeybindings()[entry.shortcut] : "";
    lines.push(
      `${pad(entry.id, 26)} ${pad(entry.needsSession ?? "home", 9)} ${pad(String(r.steps), 5)} ${pad(
        r.fromHome === null ? "—" : String(r.fromHome),
        4,
      )} ${pad(r.tabs === undefined ? "—" : String(r.tabs), 5)} ${pad(combo, 16)} ${pad(r.way ?? "—", 11)} ${[
        ...r.flags,
      ].join(", ")}`,
    );
  }
  const reachable = FEATURES.filter((f) => !f.unreachable);
  const steps = reachable.map((f) => f.path.length);
  const flagged = (flag: string) => FEATURES.filter((f) => row(f).flags.has(flag)).length;
  lines.push(
    "-".repeat(110),
    `${FEATURES.length} features (${reachable.length} reachable) · steps from start mean ${(
      steps.reduce((a, b) => a + b, 0) / steps.length
    ).toFixed(2)}, max ${Math.max(...steps)} · >3 from home: ${flagged(">3 steps")} · mouse-only: ${flagged(
      "mouse-only",
    )} · shortcut-only: ${flagged("shortcut-only")} · keyboard via shortcut only: ${flagged(
      "kbd: shortcut only",
    )} · unreachable: ${flagged("UNREACHABLE")} · Tab past the terminal: ${flagged(TERMINAL_FLAG)}`,
    "",
  );
  // Straight to stdout, not console.log: Vitest drops file-level afterAll
  // console output from its report when it runs more than one file, and the
  // point is for this table to show up in CI's `npm test` log.
  process.stdout.write(lines.join("\n") + "\n");
}

// ── Harness lifecycle ─────────────────────────────────────────────────────────

// A walk takes 2 to 3 s on the slowest CI machine, and twice that when the
// machine is busy. A test that times out also keeps running into the next one.
vi.setConfig({ testTimeout: 20_000 });

beforeAll(() => {
  // Keep the report readable: the mock's own chatter and React's act()
  // advisories (from polling effects) are noise here, not findings.
  const quiet = (level: "error" | "warn" | "info", pattern: RegExp) => {
    // Taken before the spy replaces it. Afterwards it would be the spy itself,
    // and the first message let through would call itself forever.
    const real = console[level].bind(console);
    vi.spyOn(console, level).mockImplementation((...args: unknown[]) => {
      if (!pattern.test(String(args[0]))) real(...args);
    });
  };
  quiet("error", /not wrapped in act/);
  quiet("warn", /\[bothwire-mock\]/);
  quiet("info", /\[bothwire-mock\]/);
});

beforeEach(() => {
  __setPlatformForTests("macos");
  __resetSettingsSync();
  callLog.length = 0;
});

afterEach(() => {
  for (const [k, sessions] of Object.entries(PRISTINE)) {
    FIXTURES[k as keyof typeof FIXTURES].sessions = structuredClone(sessions);
  }
  __setPlatformForTests(null);
});

afterAll(() => {
  // afterEach has unpinned the platform by now; print the macOS combos the
  // walks actually pressed.
  __setPlatformForTests("macos");
  try {
    printReport();
  } finally {
    __setPlatformForTests(null);
  }
});

// ── Static checks on the map ──────────────────────────────────────────────────

/** Every finding id the map cites, with where. */
function citedFindings(): Map<FindingId, string[]> {
  const cited = new Map<FindingId, string[]>();
  const add = (id: FindingId | undefined, where: string) => {
    if (id) cited.set(id, [...(cited.get(id) ?? []), where]);
  };
  for (const f of FEATURES) {
    for (const id of [f.keyboardGap, f.mouseGap, f.unreachable, ...(f.findings ?? [])]) add(id, f.id);
    for (const l of allLocators(f)) add(l.finding, f.id);
  }
  for (const [id, s] of Object.entries(START_STATES)) add(s.marker.finding, `start state ${id}`);
  return cited;
}

function allLocators(entry: FeatureEntry): Locator[] {
  const out: Locator[] = [...entry.path, ...(entry.back ?? [])];
  if (!isEffect(entry.target)) out.push(entry.target);
  if (entry.returnsTo) out.push(entry.returnsTo);
  return out;
}

describe("feature map: the data", () => {
  it("ids are unique", () => {
    const ids = FEATURES.map((f) => f.id);
    expect(ids.length).toBe(new Set(ids).size);
  });

  it("every path fits its step budget", () => {
    const over = FEATURES.filter((f) => f.path.length > f.maxSteps).map(
      (f) => `${f.id}: ${f.path.length} steps > maxSteps ${f.maxSteps}`,
    );
    expect(over).toEqual([]);
  });

  it("falls back to a test id only where a finding says there is no accessible name", () => {
    const bare = FEATURES.flatMap((f) =>
      allLocators(f)
        .filter((l) => l.testId && !l.finding && !l.within)
        .map((l) => `${f.id}: ${describeLocator(l)}`),
    );
    expect(bare).toEqual([]);
  });

  it("an empty path is either on arrival, behind a shortcut with a mouse gap, or unreachable", () => {
    const odd = FEATURES.filter(
      (f) => f.path.length === 0 && !f.unreachable && Boolean(f.shortcut) !== Boolean(f.mouseGap),
    ).map((f) => f.id);
    expect(odd).toEqual([]);
  });

  it("every shortcut is mapped to a feature or explained", () => {
    const mapped = new Set(FEATURES.map((f) => f.shortcut).filter(Boolean));
    const unexplained = KEY_ACTIONS.map((a) => a.id).filter((id) => !mapped.has(id) && !UNMAPPED_SHORTCUTS[id]);
    expect(unexplained).toEqual([]);
    const stale = Object.keys(UNMAPPED_SHORTCUTS).filter((id) => mapped.has(id));
    expect(stale).toEqual([]);
  });

  it("every finding cited exists and is written up in docs/dev/FeatureMap.md", () => {
    const doc = readFileSync(resolve(process.cwd(), "../docs/dev/FeatureMap.md"), "utf8");
    const cited = citedFindings();
    const missing = [...cited.keys()].filter((id) => !FINDINGS[id]);
    expect(missing).toEqual([]);
    const undocumented = (Object.keys(FINDINGS) as FindingId[]).filter((id) => !doc.includes(`### ${id}`));
    expect(undocumented).toEqual([]);
  });

  it("no entry still cites a finding that has been fixed", () => {
    const stale = [...citedFindings()]
      .filter(([id]) => FINDINGS[id]?.fixedBy)
      .map(([id, where]) => `${id} (fixed by ${FINDINGS[id].fixedBy}): ${[...new Set(where)].join(", ")}`);
    expect(stale).toEqual([]);
  });
});

// ── The walks ─────────────────────────────────────────────────────────────────

describe("feature map: pointer walk and way back", () => {
  for (const entry of FEATURES) {
    const start = entry.needsSession ?? "home";
    it(entry.id, async () => {
      const r = row(entry);
      const user = await boot(start);

      if (entry.unreachable) {
        // Still dead? Wiring it up should fail here until it gets a real path.
        await settle(100);
        expect(find(entry.target as Locator), `${entry.id} is reachable now — give it a path`).toBeNull();
        return;
      }
      if (entry.path.length === 0 && entry.mouseGap) {
        // Shortcut-only: assert it really isn't already on screen. The shortcut
        // walk below reaches it and checks the way back.
        expect(isEffect(entry.target) ? null : find(entry.target)).toBeNull();
        return;
      }

      const onStartScreen = !isEffect(entry.target) && find(entry.target) !== null;
      await walk(user, entry, "pointer");
      r.way = await wayBack(user, entry, start, onStartScreen);
    });
  }
});

describe("feature map: keyboard-only walk", () => {
  for (const entry of FEATURES.filter((f) => !f.unreachable && !(f.path.length === 0 && f.mouseGap))) {
    const start = entry.needsSession ?? "home";
    it(entry.id, async () => {
      const r = row(entry);
      const user = await boot(start);
      crossedTerminal = false;
      let walked = false;
      try {
        r.tabs = await walk(user, entry, "keyboard");
        walked = true;
      } catch (e) {
        if (!(e instanceof KeyboardGapError) || !entry.keyboardGap) throw e;
        r.tabs = "gap";
        r.flags.add(entry.shortcut ? "kbd: shortcut only" : "mouse-only");
      } finally {
        if (crossedTerminal) r.flags.add(TERMINAL_FLAG);
      }
      // A fix that makes the walk work must take its exemption with it.
      if (walked && entry.keyboardGap) {
        r.flags.add(`STALE keyboardGap ${entry.keyboardGap}`);
        throw new Error(`${entry.id} is walkable by keyboard now: delete its keyboardGap ${entry.keyboardGap}`);
      }
    });
  }
});

describe("feature map: shortcuts", () => {
  for (const entry of FEATURES.filter((f) => f.shortcut)) {
    const start = entry.needsSession ?? "home";
    it(`${entry.id} (${entry.shortcut})`, async () => {
      const r = row(entry);
      const user = await boot(start);
      // A multi-session shortcut moves off the current one; start where the
      // pointer path would have started.
      const before = mark(entry.target);
      pressShortcut(entry.shortcut!);
      await reached(entry.target, before);
      r.shortcutOk = true;
      if (entry.path.length === 0) {
        // Shortcut-only features get their way-back check here.
        r.way = await wayBack(user, entry, start);
        r.tabs = 0;
      }
    });
  }
});

// ── Coverage: nothing on the surfaces the issue names is left unmapped ────────

const COVERAGE_ROLES = ["button", "combobox", "checkbox", "textbox", "slider", "spinbutton", "tab", "separator"] as const;

function knownNames(): (string | RegExp)[] {
  const names: (string | RegExp)[] = [];
  for (const f of FEATURES) {
    for (const l of allLocators(f)) if (l.name !== undefined) names.push(l.name);
    names.push(...(f.covers ?? []));
  }
  for (const s of Object.values(START_STATES)) {
    for (const l of [s.marker, ...(s.setup ?? [])]) if (l.name !== undefined) names.push(l.name);
  }
  return names;
}

function knownTestIds(): Set<string> {
  return new Set(FEATURES.flatMap((f) => allLocators(f).map((l) => l.testId)).filter(Boolean) as string[]);
}

/** Controls in `container` that no entry, step or `covers` accounts for. */
function unmapped(container: HTMLElement): string[] {
  const q = within(container);
  const names = knownNames();
  const ids = knownTestIds();
  const out: string[] = [];
  for (const role of COVERAGE_ROLES) {
    const covered = new Set<HTMLElement>();
    for (const name of names) for (const el of q.queryAllByRole(role, { name })) covered.add(el);
    for (const el of q.queryAllByRole(role)) {
      if (covered.has(el) || ids.has(el.dataset.testid ?? "")) continue;
      const label = el.getAttribute("aria-label") ?? el.getAttribute("title") ?? el.textContent ?? "";
      out.push(`${role} "${label.trim()}"${el.dataset.testid ? ` [${el.dataset.testid}]` : ""}`);
    }
  }
  return out;
}

// Each case renders a whole surface and walks every control on it. Settings
// takes about 2.7 s on its own, close to vitest's 5 s default, and went over it
// on a busy CI runner. Give the surface walks room instead of letting runner
// load decide the result.
describe("feature map: covers every control on the surfaces it maps", { timeout: 20_000 }, () => {
  it("home screen and sessions pane", async () => {
    await boot("home");
    expect(unmapped(screen.getByTestId("home-launcher"))).toEqual([]);
    expect(unmapped(screen.getByTestId("sidebar"))).toEqual([]);
  });

  it("empty-state home screen", async () => {
    await boot("fresh");
    expect(unmapped(screen.getByTestId("home-launcher"))).toEqual([]);
  });

  it("New Connection dialog", async () => {
    const user = await boot("home");
    await perform(user, { role: "button", name: "New Connection", within: "home-launcher" }, "pointer");
    const dialog = (await locate({ role: "heading", name: "New Connection" })).closest(".dialog") as HTMLElement;
    expect(unmapped(dialog)).toEqual([]);
  });

  it("session toolbar, overflow and sessions pane", async () => {
    const user = await boot("serial");
    const toolbar = document.querySelector<HTMLElement>(".toolbar")!;
    expect(unmapped(toolbar)).toEqual([]);
    expect(unmapped(screen.getByTestId("sidebar"))).toEqual([]);
    await perform(user, { role: "button", name: "More controls" }, "pointer");
    expect(unmapped(await locate({ role: "dialog", name: "More controls" }))).toEqual([]);
  });

  it("Settings", async () => {
    const user = await boot("serial");
    await perform(user, { role: "button", name: "Settings" }, "pointer");
    const dialog = (await locate({ role: "heading", name: "Appearance" })).closest(".settings-dialog") as HTMLElement;
    expect(unmapped(dialog)).toEqual([]);
  });
});
