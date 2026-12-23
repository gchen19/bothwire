import type { Locator as PwLocator, Page } from "@playwright/test";
import { START_STATES, type Locator, type StartId, type Step } from "../../src/featureMap";
import type { MockSeed } from "../../src/devMocks";

/** Enough macros that the popover's list has to scroll. */
const MACROS = Array.from({ length: 14 }, (_, i) => ({
  id: `macro-${i}`,
  name: `Macro ${i}`,
  actions: [{ action_type: "send_text", text: `AT+${i}\r`, delay_ms: null }],
  shortcut_number: i < 9 ? i + 1 : null,
}));

/** Commands a walk needs answered that the dev fixtures don't cover. */
const RESPONSES: Record<string, unknown> = {
  macro_list: MACROS,
  connect: "mock-serial-new",
  connect_ssh: "mock-ssh-new",
  connect_shell: "mock-shell-new",
  router_traffic: [],
  modbus_server_get_registers: [],
  external_session_activity: { entries: [] },
  hex_dump: { entries: [], total_entries: 0, rx_bytes: 0, tx_bytes: 0 },
  router_hex_dump: { entries: [], total_entries: 0, rx_bytes: 0, tx_bytes: 0 },
  decoder_messages: [],
  router_decoder_messages: [],
};

/** A `featureMap.ts` locator as a Playwright one, visible matches only. */
export function find(page: Page, l: Locator): PwLocator {
  const scope = l.within ? page.getByTestId(l.within).filter({ visible: true }).first() : page;
  let loc: PwLocator;
  if (l.testId) {
    loc = scope.getByTestId(l.testId);
    // Below 900px the sessions pane is an icon rail, with its own row ids.
    const row = l.testId.match(/^sidebar-(session-.*)/);
    if (row) loc = loc.or(scope.getByTestId(`rail-${row[1]}`));
  } else if (l.text) {
    loc = scope.getByText(l.text, { exact: true });
  } else {
    // The map writes shortcuts the macOS way; this may run on any platform.
    const shortcut = typeof l.name === "string" ? l.name.match(/^Cmd\+(.*)/) : null;
    loc = scope.getByRole(l.role!, {
      name: shortcut ? new RegExp(`^(Cmd|Ctrl)\\+${shortcut[1].replaceAll("+", "\\+")}$`) : l.name,
      exact: typeof l.name === "string",
      pressed: l.pressed,
      selected: l.selected,
    });
  }
  return loc.filter({ visible: true }).nth(l.nth ?? 0);
}

/** Open the app at one of the feature map's start states. */
export async function boot(page: Page, id: StartId) {
  const start = START_STATES[id];
  const seed: MockSeed = {
    settings: start.settings as MockSeed["settings"],
    sessions: start.sessions,
    responses: RESPONSES,
  };
  await page.addInitScript((s) => {
    (window as unknown as { __BOTHWIRE_MOCK_SEED__: unknown }).__BOTHWIRE_MOCK_SEED__ = s;
  }, seed);
  await page.goto(`/?fixture=${start.fixture}`);
  for (const step of start.setup ?? []) await perform(page, step);
  await find(page, start.marker).waitFor();
}

/**
 * Do one step the way a user would, after checking that they could: Playwright's
 * own click scrolls a clipped control into view first, even inside a container
 * a user cannot scroll, and would pass on exactly the bug this suite is for.
 */
export async function perform(page: Page, step: Step) {
  let target = find(page, step);
  // Below a certain width the toolbar moves some actions into its ⋯ menu.
  const more = page.getByRole("button", { name: "More controls", exact: true });
  await target.or(more).first().waitFor();
  if (!(await target.isVisible()) && (await more.isVisible()) && !(await more.evaluate(unreachable))) {
    await more.click();
  }
  target = find(page, step);
  await target.waitFor();

  const problem = await target.evaluate(unreachable);
  if (problem) throw new Error(problem);
  if (step.action === "select") await target.selectOption(step.value!);
  else if (step.action === "type") await target.fill(step.value!);
  else if (step.action === "contextmenu") await target.click({ button: "right" });
  else if (step.action === "dblclick") await target.dblclick();
  else if (step.action === "focus") await target.focus();
  else await target.click();
}

/**
 * Why a user could not click `el`, or null if they could: it must be the
 * topmost element at its own centre. Containers that are meant to scroll are
 * scrolled to it first; clipped ones are not. Runs in the page.
 */
export function unreachable(el: Element): string | null {
  const scrolls = (v: string) => v === "auto" || v === "scroll";
  for (let p = el.parentElement; p; p = p.parentElement) {
    const style = getComputedStyle(p);
    const box = p.getBoundingClientRect();
    const own = el.getBoundingClientRect();
    if (scrolls(style.overflowY)) {
      p.scrollTop += (own.top + own.bottom) / 2 - (box.top + box.bottom) / 2;
    }
    if (scrolls(style.overflowX)) {
      p.scrollLeft += (own.left + own.right) / 2 - (box.left + box.right) / 2;
    }
  }
  const name = (e: Element) =>
    e.getAttribute("data-testid") ||
    e.getAttribute("aria-label") ||
    e.getAttribute("title") ||
    (e.textContent ?? "").trim().slice(0, 40) ||
    `<${e.tagName.toLowerCase()} class="${e.getAttribute("class") ?? ""}">`;
  const r = el.getBoundingClientRect();
  const x = (r.left + r.right) / 2;
  const y = (r.top + r.bottom) / 2;
  const at = `centre ${Math.round(x)},${Math.round(y)} in ${innerWidth}x${innerHeight}`;
  const hit = document.elementFromPoint(x, y);
  if (!hit) return `"${name(el)}" is outside the window (${at})`;
  const labels = Array.from((el as HTMLInputElement).labels ?? []);
  if (el.contains(hit) || labels.some((l) => l.contains(hit))) return null;
  return `"${name(el)}" is covered by or clipped to "${name(hit)}" (${at})`;
}

/** Every control a user could want to press inside `layer`, or on the page. */
const CONTROLS =
  'button, input, select, textarea, summary, a[href], [role="tab"], [role="menuitem"], [role="separator"][tabindex]';

/** Menus, popovers and dialogs. The last one open is the one in front. */
export const LAYERS = '[role="dialog"], [role="menu"], [data-testid="batch-options-popover"]';

/**
 * Reasons any control on screen cannot be clicked. With a menu, popover or
 * dialog open only its own controls count — it is meant to cover the rest.
 */
export async function unreachableControls(page: Page): Promise<string[]> {
  const layer = page.locator(LAYERS).filter({ visible: true }).last();
  const scope = (await layer.count()) ? layer : page.locator("body");
  // xterm's own hidden textarea is not a control.
  const controls = scope.locator(CONTROLS).filter({ visible: true }).and(page.locator(":not(.xterm *)"));
  const problems = await Promise.all((await controls.all()).map((c) => c.evaluate(unreachable)));
  return problems.filter((p): p is string => p !== null);
}
