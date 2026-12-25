// Keyboard-only use of the whole app (gh #322).
//
// `e2e/specs/a11y.e2e.ts` gates axe's findings, and axe is the floor: it cannot
// tell whether a keyboard user can actually get anywhere. This suite walks the
// real `App` with Tab, Enter, Space and the arrow keys — never a click — and
// asserts four things axe cannot:
//
//   1. Tab order. Focus moves through each screen in reading order — sessions
//      pane, then toolbar, then terminal, then the panes beside and below it —
//      with nothing unreachable.
//   2. Names. Every button has an accessible name, and every *icon-only* button
//      has one a screen reader is guaranteed to read: `aria-label` or
//      `aria-labelledby`, not just a `title` (which some screen readers skip
//      and touch devices never show).
//   3. Toggles say they are toggles (`aria-pressed`), and flip from the keyboard.
//   4. Every pane boundary is a focusable, named separator the arrow keys move.
//
// The dialogs, menus and session rows have their own component-level suites
// (`dialogs.a11y.test.tsx`, `menus.a11y.test.tsx`); this one is the integration
// view, through the real App, of the states a user can actually reach.

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen, waitFor, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import App from "../App";
import { __resetSettingsSync } from "../settingsSync";
import { __setPlatformForTests } from "../platform";
import TransferDialog from "../components/TransferDialog";
import ProfileManager from "../components/ProfileManager";
import MacroEditor from "../components/MacroEditor";
import RouterView from "../components/RouterView";
import ExternalSessionPane from "../components/ExternalSessionPane";

// xterm needs a canvas jsdom doesn't have, so it is mocked — but the mock adds
// the one thing that matters to a keyboard user: xterm's helper <textarea>,
// which is the terminal's Tab stop in the real app (it sets `tabIndex = 0` on
// it). Without it the tab-order assertions would skip the terminal entirely.
vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    options: Record<string, unknown> = {};
    open = (el: HTMLElement) => {
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      ta.setAttribute("aria-label", "Terminal input");
      ta.tabIndex = 0;
      el.appendChild(ta);
    };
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
    }
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
  },
}));

const SETTINGS = {
  font_size: 14,
  font_family: "JetBrains Mono",
  line_ending: "cr_to_crlf",
  local_echo: false,
  echo_tx_gray: false,
  scrollback: 10000,
  theme: "dark",
  language: "en",
  sidebar_mode: "expanded",
  sidebar_width: 220,
  layout: "sidebar",
  show_hex_view: false,
  show_decoder: false,
  show_script: false,
  default_baud: 115200,
  default_data_bits: 8,
  default_stop_bits: 1,
  default_parity: "none",
  default_flow_control: "none",
  hex_color_rules: [{ pattern: "0D", color: "#ff0000" }],
  keybindings: {},
};

const PROFILE = {
  id: "p1",
  name: "Arduino Uno",
  port: "/dev/ttyUSB0",
  baud_rate: 9600,
  data_bits: 8,
  stop_bits: 1,
  parity: "none",
  flow_control: "none",
  last_used: null,
};

function mockBackend(settings: Record<string, unknown> = SETTINGS) {
  vi.mocked(invoke).mockImplementation(((cmd: string) => {
    switch (cmd) {
      case "get_settings":
      case "update_settings":
        return Promise.resolve({ ...settings });
      case "list_ports":
        return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      case "get_auto_reconnect":
        return Promise.resolve(false);
      case "profile_list":
        return Promise.resolve([PROFILE]);
      case "external_session_activity":
        return Promise.resolve({ entries: [], clients: [] });
      case "discover_external_sessions":
        return Promise.resolve({ sessions: [], reaped: [] });
      case "json_plugins_list":
        return Promise.resolve([{ id: "pl1", name: "NMEA", description: "" }]);
      case "protocol_dictionaries_list":
        return Promise.resolve([{ id: "d1", name: "AT", description: "" }]);
      default:
        return Promise.resolve([]);
    }
  }) as never);
}

const handlerFor = (event: string) =>
  vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
    | ((e: { payload: unknown }) => void)
    | undefined;

const SERIAL = {
  id: "s1",
  sessionType: "serial",
  name: "/dev/ttyUSB0",
  port: "/dev/ttyUSB0",
  baud: 115200,
  connected: true,
};

async function renderApp(settings: Record<string, unknown> = SETTINGS) {
  mockBackend(settings);
  const user = userEvent.setup();
  render(<App />);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));
  return user;
}

/** Simulate the backend announcing sessions. */
async function announce(sessions: Array<Record<string, unknown>>) {
  await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());
  act(() => handlerFor("sessions-changed")!({ payload: sessions }));
}

async function renderConnected(settings: Record<string, unknown> = SETTINGS) {
  const user = await renderApp(settings);
  await announce([SERIAL]);
  await screen.findByTestId("hex-view-toggle");
  return user;
}

/** Tab from <body> until focus wraps; return every stop, in order. */
async function walkTabOrder(user: ReturnType<typeof userEvent.setup>, limit = 120) {
  (document.activeElement as HTMLElement | null)?.blur();
  const stops: HTMLElement[] = [];
  for (let i = 0; i < limit; i++) {
    await user.tab();
    const el = document.activeElement as HTMLElement;
    if (el === document.body || stops.includes(el)) break;
    stops.push(el);
  }
  return stops;
}

const id = (el: Element) =>
  (el as HTMLElement).dataset.testid ??
  el.getAttribute("aria-label") ??
  `${el.tagName.toLowerCase()}:${(el.textContent ?? "").trim().slice(0, 20)}`;

/**
 * Buttons that show only an icon and have no name a screen reader is certain
 * to read. A `title` alone doesn't count (the issue says as much): it is the
 * accessible name of last resort, skipped by some screen-reader configurations
 * and never shown on touch.
 */
function iconOnlyWithoutLabel(root: ParentNode = document) {
  return Array.from(root.querySelectorAll<HTMLElement>('button, [role="button"]')).filter((b) => {
    if ((b.textContent ?? "").trim() !== "") return false;
    if (b.getAttribute("aria-label")?.trim()) return false;
    const by = b.getAttribute("aria-labelledby");
    const byText = by
      ?.split(/\s+/)
      .map((ref) => document.getElementById(ref)?.textContent ?? "")
      .join("")
      .trim();
    return !byText;
  });
}

/** Both halves of the names criterion, for whatever is on screen now. */
function expectEveryButtonNamed(where: string) {
  const unnamed = screen.queryAllByRole("button", { name: "" });
  expect(
    unnamed.map((b) => b.outerHTML.slice(0, 120)),
    `${where}: buttons with no accessible name at all`,
  ).toEqual([]);
  expect(
    iconOnlyWithoutLabel().map((b) => `${id(b)} (title=${b.getAttribute("title")})`),
    `${where}: icon-only buttons named only by a title`,
  ).toEqual([]);
}

beforeEach(() => {
  __setPlatformForTests("linux");
  vi.clearAllMocks();
  __resetSettingsSync();
  localStorage.clear();
});
afterEach(() => __setPlatformForTests(null));

describe("tab order (gh #322)", () => {
  it("home: sessions pane, then the launcher", async () => {
    const user = await renderApp();
    await screen.findByTestId("home-port-0");
    const stops = (await walkTabOrder(user)).map(id);
    expect(stops).toEqual([
      "sidebar-new-connection",
      "sidebar-resizer",
      "home-port-0",
      expect.stringMatching(/^home-/),
      ...stops.slice(4),
    ]);
    // Everything after the sessions pane belongs to the launcher, and the
    // launcher's own New Connection and Refresh are both reachable.
    const launcher = stops.slice(2);
    expect(launcher.every((s) => s.startsWith("home-"))).toBe(true);
    expect(launcher).toContain("home-new-connection");
    expect(launcher).toContain("home-refresh");
  });

  it("connection dialog: opened with Enter, walked inside, left with Escape", async () => {
    const user = await renderApp();
    const opener = await screen.findByTestId("home-new-connection");
    opener.focus();
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "New Connection" });
    // Focus lands on the selected connection type; the tablist is one stop.
    expect(screen.getByTestId("tab-serial")).toHaveFocus();

    const order: string[] = [];
    for (let i = 0; i < 40; i++) {
      const el = document.activeElement as HTMLElement;
      expect(dialog.contains(el), `focus left the dialog at stop ${i}`).toBe(true);
      if (order.includes(id(el))) break;
      order.push(id(el));
      await user.tab();
    }
    expect(order[0]).toBe("tab-serial");
    expect(order.filter((s) => s.startsWith("tab-"))).toEqual(["tab-serial"]);
    // Top to bottom: port, then baud, then the footer.
    const at = (s: string) => order.indexOf(s);
    expect(at("serial-port-select")).toBeGreaterThan(0);
    expect(at("serial-baud-select")).toBeGreaterThan(at("serial-port-select"));
    expect(order[order.length - 1]).toMatch(/cancel|connect-btn/i);

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });

  it("Settings: close first, then the sections top to bottom, Reset last", async () => {
    const user = await renderConnected();
    const opener = screen.getByRole("button", { name: "Settings" });
    opener.focus();
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(screen.getByTestId("settings-close")).toHaveFocus();

    const order: string[] = [];
    for (let i = 0; i < 200; i++) {
      const el = document.activeElement as HTMLElement;
      expect(dialog.contains(el), `focus left Settings at stop ${i}`).toBe(true);
      if (order.includes(id(el))) break;
      order.push(id(el));
      await user.tab();
    }
    const at = (s: string) => order.indexOf(s);
    const sequence = [
      "settings-close",
      "settings-language",
      "settings-font-family",
      "settings-font-size",
      "settings-theme-mode",
      "settings-layout",
      "settings-line-ending",
      "settings-baud",
      "settings-flow-control",
    ];
    for (const s of sequence) expect(at(s), `${s} is unreachable`).toBeGreaterThanOrEqual(0);
    expect(sequence.map(at)).toEqual([...sequence.map(at)].sort((a, b) => a - b));
    expect(order[order.length - 1]).toBe("settings-reset");

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });

  /** Which part of the window an element is in, in reading order. */
  const region = (el: HTMLElement) => {
    if (el.closest('[data-testid="sidebar"]')) return 0;
    if (el.closest(".toolbar")) return 1;
    if (el.closest('[data-testid="terminal-container"]')) return 2;
    if (el.matches('[data-testid="script-panel-splitter"]') || el.closest(".script-panel-wrap"))
      return 4;
    return 3; // the content splitter and the right-hand panes
  };

  it("connected session: sessions pane → toolbar → terminal", async () => {
    const user = await renderConnected();
    const stops = await walkTabOrder(user);
    const regions = stops.map(region);
    expect(regions, stops.map(id).join(", ")).toEqual([...regions].sort((a, b) => a - b));
    expect(new Set(regions)).toEqual(new Set([0, 1, 2]));

    const names = stops.map(id);
    expect(names.slice(0, 2)).toEqual(["sidebar-new-connection", "sidebar-session-s1"]);
    // The toolbar runs navigation → actions → toggles → overflow, and the
    // terminal is the next stop after it.
    const toolbar = names.filter((_, i) => regions[i] === 1);
    expect(toolbar[0]).toBe("sidebar-toggle");
    expect(toolbar[toolbar.length - 1]).toBe("toolbar-overflow");
    expect(toolbar.indexOf("toolbar-clear")).toBeLessThan(toolbar.indexOf("hex-view-toggle"));
    expect(names[names.indexOf("toolbar-overflow") + 1]).toBe("Terminal input");
  });

  it("connected session with every pane open: … terminal → side panes → script panel", async () => {
    const user = await renderConnected();
    for (const toggle of ["hex-view-toggle", "decoder-toggle", "script-toggle"]) {
      screen.getByTestId(toggle).focus();
      await user.keyboard(" ");
    }
    await screen.findByTestId("hex-view");
    await screen.findByTestId("decoder-pane");

    const stops = await walkTabOrder(user, 250);
    const regions = stops.map(region);
    expect(regions, stops.map(id).join(", ")).toEqual([...regions].sort((a, b) => a - b));
    expect(new Set(regions)).toEqual(new Set([0, 1, 2, 3, 4]));

    // Straight from the terminal to the divider beside it, and every divider
    // on screen is somewhere in the walk.
    const names = stops.map(id);
    expect(names[names.indexOf("Terminal input") + 1]).toBe("content-splitter");
    for (const sep of screen.getAllByRole("separator")) {
      expect(stops, `separator "${sep.getAttribute("aria-label")}" is unreachable`).toContain(sep);
    }
  });
});

describe("icon-only buttons have names (gh #322)", () => {
  it("home, with the sessions pane expanded", async () => {
    await renderApp();
    await screen.findByTestId("home-port-0");
    await screen.findByText("Arduino Uno");
    expectEveryButtonNamed("home");
  });

  it("home, with the sessions pane as a rail", async () => {
    await renderApp({ ...SETTINGS, sidebar_mode: "rail" });
    await screen.findByTestId("sidebar-rail");
    await announce([SERIAL]);
    await screen.findByTestId("rail-session-s1");
    expectEveryButtonNamed("rail");
  });

  it("a connected serial session, with every pane and the overflow open", async () => {
    const user = await renderConnected();
    for (const toggle of ["hex-view-toggle", "decoder-toggle", "activity-toggle", "script-toggle"]) {
      screen.getByTestId(toggle).focus();
      await user.keyboard(" ");
    }
    screen.getByTestId("toolbar-overflow").focus();
    await user.keyboard("{Enter}");
    await screen.findByTestId("toolbar-overflow-panel");
    expectEveryButtonNamed("connected session");

    // The specific ones a screen-reader user hunts for, by role and name.
    for (const name of [
      "Sessions pane: expanded / rail / hidden",
      "Settings",
      "Toggle Modbus Client",
      "More controls",
      "Decrease Font Size",
      "Increase Font Size",
      "Close session",
      "New Connection",
    ]) {
      expect(screen.getAllByRole("button", { name }).length, name).toBeGreaterThan(0);
    }
  });

  it("the tabs layout, with two sessions", async () => {
    await renderApp({ ...SETTINGS, layout: "tabs" });
    await announce([SERIAL, { ...SERIAL, id: "s2", name: "/dev/ttyACM0", port: "/dev/ttyACM0" }]);
    await screen.findByTestId("tab-strip");
    expectEveryButtonNamed("tabs layout");
  });

  it("the Modbus panel", async () => {
    const user = await renderApp();
    await screen.findByTestId("home-port-0");
    screen.getByTestId("home-new-connection").focus();
    await user.keyboard("{Enter}");
    await screen.findByRole("dialog");
    screen.getByTestId("tab-serial").focus();
    await user.keyboard("{End}");
    screen.getByTestId("connect-btn").focus();
    await user.keyboard("{Enter}");
    await screen.findByTestId("modbus-panel");
    expectEveryButtonNamed("Modbus panel");
  });

  it("Settings", async () => {
    const user = await renderApp();
    await user.keyboard("{Control>},{/Control}");
    await screen.findByRole("dialog", { name: "Settings" });
    await screen.findByText("NMEA");
    expectEveryButtonNamed("Settings");
  });

  it.each(["serial", "ssh", "shell", "router", "modbus"])(
    "the connection dialog's %s tab",
    async (tab) => {
      const user = await renderApp();
      await screen.findByTestId("home-new-connection");
      screen.getByTestId("home-new-connection").focus();
      await user.keyboard("{Enter}");
      await screen.findByRole("dialog");
      screen.getByTestId(`tab-${tab}`).focus();
      await user.keyboard("{Enter}");
      expectEveryButtonNamed(`connection dialog (${tab})`);
    },
  );

  it("the transfer dialog, profile manager and macro editor", async () => {
    mockBackend();
    vi.mocked(invoke).mockImplementation(((cmd: string) =>
      Promise.resolve(
        cmd === "profile_list"
          ? [PROFILE]
          : cmd === "macro_list"
            ? [
                {
                  id: "m1",
                  name: "Reset",
                  actions: [{ action_type: "send_text", text: "AT", delay_ms: null }],
                  shortcut_number: 1,
                },
              ]
            : [],
      )) as never);
    const user = userEvent.setup();

    const transfer = render(<TransferDialog open onClose={vi.fn()} />);
    expectEveryButtonNamed("transfer dialog");
    transfer.unmount();

    const profiles = render(<ProfileManager open onClose={vi.fn()} onConnect={vi.fn()} />);
    await screen.findByText("Arduino Uno");
    expectEveryButtonNamed("profile manager");
    profiles.unmount();

    render(<MacroEditor open onClose={vi.fn()} onMacrosChanged={vi.fn()} />);
    await screen.findByText("Reset");
    expectEveryButtonNamed("macro editor");
    // Editing a macro adds the per-action move/remove buttons.
    screen.getByRole("button", { name: "Edit" }).focus();
    await user.keyboard("{Enter}");
    await screen.findByTestId("macro-name-input");
    await screen.findByRole("button", { name: /remove action/i });
    expectEveryButtonNamed("macro editor, editing");
  });

  it("the router view and an external session's pane", async () => {
    const router = render(<RouterView visible showHex showDecoder />);
    expectEveryButtonNamed("router view");
    router.unmount();

    mockBackend();
    render(
      <ExternalSessionPane
        session={{
          id: "ext1",
          portName: "/dev/ttyUSB1",
          baudRate: 115200,
          connected: true,
          external: true,
          externalHost: "direct",
          externalPid: 4242,
        }}
      />,
    );
    expectEveryButtonNamed("external session");
  });
});

describe("toggle buttons expose aria-pressed (gh #322)", () => {
  it("every toolbar toggle carries it, and Space flips it", async () => {
    const user = await renderConnected();
    const toggles = Array.from(document.querySelectorAll<HTMLElement>(".toolbar-toggle"));
    expect(toggles.length).toBeGreaterThanOrEqual(8);
    for (const t of toggles) {
      expect(["true", "false"], `${id(t)} has no aria-pressed`).toContain(
        t.getAttribute("aria-pressed"),
      );
    }

    const hex = screen.getByRole("button", { name: "Toggle Hex View", pressed: false });
    hex.focus();
    await user.keyboard(" ");
    expect(hex).toHaveAttribute("aria-pressed", "true");
    expect(await screen.findByTestId("hex-view")).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(hex).toHaveAttribute("aria-pressed", "false");
  });
});

describe("pane splitters from the keyboard (gh #238, #322)", () => {
  // jsdom lays nothing out, so every container measures 0×0 and every
  // keyboard step would clamp to the minimum. Give the splitter containers a
  // real size so the steps are visible.
  let rect: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
      () =>
        ({
          x: 0,
          y: 0,
          left: 0,
          top: 0,
          right: 1000,
          bottom: 800,
          width: 1000,
          height: 800,
          toJSON: () => ({}),
        }) as DOMRect,
    );
  });
  afterEach(() => rect.mockRestore());

  it("every separator on screen is focusable, named, and has a value", async () => {
    const user = await renderConnected();
    for (const toggle of ["hex-view-toggle", "decoder-toggle", "script-toggle"]) {
      screen.getByTestId(toggle).focus();
      await user.keyboard(" ");
    }
    await screen.findByTestId("decoder-pane");
    const seps = screen.getAllByRole("separator");
    // Sessions pane edge, terminal|panels, hex|decoder, terminal/script.
    expect(seps.length).toBeGreaterThanOrEqual(4);
    for (const sep of seps) {
      const name = sep.getAttribute("aria-label");
      expect(name?.trim(), sep.outerHTML.slice(0, 100)).toBeTruthy();
      expect(sep.tabIndex, `${name} is not focusable`).toBe(0);
      expect(sep.getAttribute("aria-valuenow"), `${name} has no value`).not.toBeNull();
    }
  });

  it("the terminal|panels divider moves on the arrow keys", async () => {
    const user = await renderConnected();
    screen.getByTestId("hex-view-toggle").focus();
    await user.keyboard(" ");
    const sep = await screen.findByRole("separator", {
      name: "Resize the terminal and side panels",
    });
    const pane = sep.previousElementSibling as HTMLElement;
    sep.focus();
    await user.keyboard("{ArrowRight}");
    const after = parseFloat(pane.style.flexBasis);
    expect(after).toBeGreaterThan(0);
    await user.keyboard("{ArrowLeft}{ArrowLeft}");
    expect(parseFloat(pane.style.flexBasis)).toBeLessThan(after);
  });

  it("the sessions pane edge moves on the arrow keys and persists", async () => {
    const user = await renderApp();
    const sep = await screen.findByRole("separator", { name: /resize the sessions pane/i });
    sep.focus();
    await user.keyboard("{ArrowRight}");
    await waitFor(() =>
      expect(screen.getByTestId("sidebar").style.width).toBe("236px"),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "update_settings",
        expect.objectContaining({
          newSettings: expect.objectContaining({ sidebar_width: 236 }),
        }),
      ),
    );
  });
});

describe("focus visibility (gh #322)", () => {
  // jsdom doesn't paint, so a focus ring can't be observed — but the way one is
  // lost can be read straight off the stylesheet: `outline: none` with nothing
  // in its place. Every rule that removes the UA outline must have a `:focus`
  // or `:focus-visible` rule for the same selector that draws something else.
  const CSS_FILES = ["src/styles.css", "src/components/ResizableSplitter.css"].map((f) =>
    readFileSync(resolve(process.cwd(), f), "utf8").replace(/\/\*[\s\S]*?\*\//g, ""),
  );
  const rules = CSS_FILES.flatMap((css) =>
    Array.from(css.matchAll(/([^{}]+)\{([^{}]*)\}/g)).map((m) => ({
      selectors: m[1].split(",").map((s) => s.trim()),
      body: m[2],
    })),
  );

  it("never removes the outline without a replacement", () => {
    const removed = rules
      .filter((r) => /(^|;)\s*outline\s*:\s*(none|0)\s*(;|$)/.test(r.body))
      .flatMap((r) => r.selectors)
      .filter((s) => !/:focus/.test(s));
    const replaced = (sel: string) =>
      rules.some(
        (r) =>
          r.selectors.some((s) => s === `${sel}:focus` || s === `${sel}:focus-visible`) &&
          /(outline|border-color|box-shadow|background)\s*:/.test(r.body),
      );
    expect(removed.length).toBeGreaterThan(0);
    expect(removed.filter((s) => !replaced(s))).toEqual([]);
  });

  it("draws a ring on the newly focusable session rows, tabs and sessions-pane edge", () => {
    for (const sel of [".sidebar-session", ".tab", ".sidebar-resizer"]) {
      expect(
        rules.some((r) => r.selectors.includes(`${sel}:focus-visible`) && /outline\s*:/.test(r.body)),
        `${sel}:focus-visible`,
      ).toBe(true);
    }
  });
});

// Found while writing this suite and deliberately not fixed in gh #322: each is
// a design decision, not a missing attribute. They are `todo` rather than
// absent so the gap stays visible here, where the next person will look.
describe("deferred keyboard gaps (follow-ups to gh #322)", () => {
  // xterm turns Tab and Shift+Tab into `\t` / `ESC [ Z` for the device, which a
  // shell or a firmware console needs — so once focus is in the terminal, no
  // key moves it out again (WCAG 2.1.2, No Keyboard Trap). The fix needs a
  // chosen escape (VS Code's Ctrl+M "Tab moves focus" toggle is the usual
  // model) via `attachCustomKeyEventHandler`, plus a visible hint. Follow-up:
  // "Terminal is a keyboard trap: add a Tab-moves-focus toggle".
  it.todo("the terminal can be left with the keyboard alone");

  // The macro list's Edit button closes the list and opens the editor in one
  // commit, so the editor's opener is gone by the time it closes and focus
  // falls to <body>. Needs the editor to be told where to return focus (the
  // toolbar's Macros button). Follow-up: "Macro editor: return focus to the
  // Macros toolbar button on close".
  it.todo("closing the macro editor opened from the macro list returns focus to Macros");

  // A tab renamed with F2 (or double-click) returns focus nowhere when the
  // input commits or cancels; it should land back on the tab. Same follow-up
  // as the session-list semantics below.
  it.todo("committing or cancelling a tab rename returns focus to the tab");

  // Session rows and tabs are Tab stops with Enter/Space/Shift+F10 now, but are
  // not exposed as a listbox/tablist with roving focus, because each holds its
  // own close button and both `option` and `tab` have presentational children.
  // Doing it properly is a structural change (a grid, or moving close into the
  // context menu) with visual-baseline cost. Follow-up: "Sessions list and tab
  // strip: one Tab stop with arrow-key navigation".
  it.todo("the sessions list is one Tab stop walked with the arrow keys");
});
