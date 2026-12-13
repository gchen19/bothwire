// The feature map (gh #324).
//
// One entry per user-facing feature: where it starts, the controls a user
// presses to reach it — each a role + accessible name, the way assistive tech
// and Testing Library both address a control — what should then be on screen,
// and how many steps that is allowed to cost.
//
// `src/__tests__/featureMap.test.tsx` walks every entry twice against the
// browser dev-mode mocks (`devMocks.ts`): once by pointer, once by keyboard
// alone (Tab / Enter / Space / arrow keys / native select). It also checks the
// way back (Escape, or a visible close/back control) and prints a depth report.
// The review of what the map shows is `docs/FeatureMap.md`; every `F…` id below
// is written up there.
//
// Pure data on purpose: no React, no Tauri, no Testing Library. A refactor that
// moves a feature has to change a line here, in a diff someone reads.

/** ARIA roles the paths use. */
export type Role =
  | "button"
  | "tab"
  | "combobox"
  | "checkbox"
  | "textbox"
  | "heading"
  | "separator"
  | "slider"
  | "spinbutton"
  | "dialog"
  | "menu"
  | "menuitem";

/**
 * How a control or a screen is found.
 *
 * `role` + `name` is the norm. `testId` is the fallback **only** for something
 * with no accessible role or name, and an entry that needs it must say which
 * finding records that (`finding`). `text` is for static copy that is the
 * target itself. `within` narrows to a container by test id — needed only where
 * two controls on one screen share a name (F13).
 */
export interface Locator {
  role?: Role;
  name?: string | RegExp;
  testId?: string;
  text?: string | RegExp;
  /** Toggle state, for a target that is a pressed `aria-pressed` button. */
  pressed?: boolean;
  /** Selection state, for a target that is a selected tab. */
  selected?: boolean;
  /** Which match, when several share a role and name on one screen (F13). */
  nth?: number;
  /** Test id of the container to search in. */
  within?: string;
  /** The finding that explains why this locator is not role + name. */
  finding?: FindingId;
}

/**
 * One interaction. `click` is the default.
 *
 * - `select` picks `value` in a native `<select>`. By keyboard it is reached by
 *   Tab and operated as the platform's own control.
 * - `focus` is a control whose job is to be focused and then operated with keys
 *   (a splitter). By pointer it only has to exist.
 * - `contextmenu` and `dblclick` are pointer gestures. The keyboard walk
 *   presses the step's `keys` instead, on the focused control; a step with
 *   neither is mouse-only and its entry must carry a `keyboardGap`.
 *
 * By keyboard, a step is reached with Tab — or, for a `tab` or `menuitem` that
 * is not itself a Tab stop (roving focus, since gh #322), with Tab to its
 * tablist or menu and then the arrow keys.
 */
export interface Step extends Locator {
  action?: "click" | "select" | "type" | "focus" | "contextmenu" | "dblclick";
  value?: string;
  /** The keyboard twin of a `contextmenu` or `dblclick`, in user-event
   *  `keyboard()` syntax, pressed with the control focused. */
  keys?: string;
}

/**
 * What "reached" means. Either something on screen, or — for a control whose
 * effect is a backend call, a native file dialog or the terminal itself — that
 * the effect fired. `calls` names it as `invoke:<command>`, `dialog:open`,
 * `dialog:save` or `terminal:clear`.
 */
export type Target = Locator | { calls: string };

/** Where a walk starts. See `START_STATES`. */
export type StartId =
  | "home"
  | "fresh"
  | "serial"
  | "shell"
  | "router"
  | "modbus"
  | "external"
  | "tabs";

export type Area =
  | "home"
  | "connect"
  | "toolbar"
  | "overflow"
  | "panes"
  | "script"
  | "sessions"
  | "settings"
  | "router"
  | "modbus"
  | "external"
  | "tabs";

export interface FeatureEntry {
  id: string;
  name: string;
  area: Area;
  /**
   * The screen the path starts from. Omitted means the home screen. A session
   * is itself one step from home (a recent, a detected port), so a feature that
   * needs one costs its path plus that.
   */
  needsSession?: Exclude<StartId, "home">;
  /** Controls pressed, in order, from the start screen. */
  path: Step[];
  target: Target;
  /** `KEY_ACTIONS` id of the shortcut that reaches the same target, if any. */
  shortcut?: string;
  /** Gate: `path.length` may not exceed this. */
  maxSteps: number;
  /** The walk can't be done from the keyboard alone; the finding says why. */
  keyboardGap?: FindingId;
  /** No visible control reaches it (an empty `path`); the finding says why. */
  mouseGap?: FindingId;
  /** The way back when Escape doesn't do it: pressed in order, by pointer. */
  back?: Step[];
  /** Where the way back lands, when not the start screen. */
  returnsTo?: Locator;
  /**
   * The feature has no "previous screen" to go back to — it ends one (closing
   * a session). The way-back check then asserts it lands on `returnsTo`, a root,
   * rather than a dead end.
   */
  oneWay?: string;
  /** The feature exists in code but nothing reaches it. The test asserts that
   *  is still true, so wiring it up fails loudly until it gets a real path. */
  unreachable?: FindingId;
  /** Other control names on the target screen this entry accounts for, for
   *  the coverage check (a pair of selects, a stepper's other half). */
  covers?: (string | RegExp)[];
  findings?: FindingId[];
}

export interface StartState {
  label: string;
  /** `devMocks.ts` fixture to boot. */
  fixture: "empty" | "fresh" | "serial" | "external" | "modbus";
  /** Settings layered over the fixture's, so a walk starts from a clean screen. */
  settings?: Record<string, unknown>;
  /** Replaces `list_sessions` — for session types the dev fixtures don't carry. */
  sessions?: Array<{
    id: string;
    sessionType: string;
    port: string;
    baud: number;
    connected: boolean;
    clientCount?: number;
  }>;
  /** Clicks that get there, not counted as the feature's steps. */
  setup?: Step[];
  /** Present when this screen is showing. */
  marker: Locator;
  /** Steps from the home screen to this state, for the report. */
  fromHome: number | null;
}

const CLEAN_PANES = { show_hex_view: false, show_decoder: false, show_script: false, show_activity: false };

export const START_STATES: Record<StartId, StartState> = {
  home: {
    label: "Home launcher with recents, ports and profiles",
    fixture: "empty",
    marker: { role: "heading", name: "Binate" },
    fromHome: 0,
  },
  fresh: {
    label: "First launch: nothing to list",
    fixture: "fresh",
    marker: { role: "heading", name: "Binate" },
    fromHome: 0,
  },
  serial: {
    label: "One connected serial session",
    fixture: "serial",
    settings: CLEAN_PANES,
    marker: { role: "button", name: "Break" },
    fromHome: 1,
  },
  shell: {
    label: "One local shell session",
    fixture: "fresh",
    sessions: [
      { id: "mock-shell-1", sessionType: "shell", port: "Local Shell", baud: 0, connected: true },
    ],
    settings: CLEAN_PANES,
    marker: { role: "button", name: "Clear" },
    fromHome: 1,
  },
  router: {
    label: "A running router session",
    fixture: "empty",
    setup: [
      { role: "button", name: "New Connection", within: "home-launcher" },
      { role: "tab", name: "Router" },
      { role: "combobox", name: "Port", nth: 0, action: "select", value: "/dev/ttyUSB0" },
      { role: "combobox", name: "Port", nth: 1, action: "select", value: "/dev/ttyUSB1" },
      { role: "button", name: "Connect" },
    ],
    marker: { role: "button", name: "Emergency Stop" },
    fromHome: 5,
  },
  modbus: {
    label: "A Modbus client and a Modbus server session",
    fixture: "modbus",
    marker: { role: "tab", name: "Client" },
    fromHome: 3,
  },
  external: {
    label: "A local session plus one owned by another process",
    fixture: "external",
    settings: CLEAN_PANES,
    marker: { role: "button", name: "Break" },
    fromHome: 1,
  },
  tabs: {
    label: "Tabs layout with two serial sessions",
    fixture: "serial",
    settings: { ...CLEAN_PANES, layout: "tabs" },
    sessions: [
      { id: "mock-serial-1", sessionType: "serial", port: "/dev/ttyUSB0", baud: 115200, connected: true },
      { id: "mock-serial-2", sessionType: "serial", port: "/dev/ttyUSB1", baud: 9600, connected: true },
    ],
    marker: { testId: "tab-strip", finding: "F12" },
    fromHome: null, // a persisted Settings choice, not a per-visit path
  },
};

/** The external fixture's other-process session (devMocks.ts). */
const EXTERNAL_ROW = "sidebar-session-7f3a1c92-0e4d-4b8a-9f21-6d0c5e8a4b13";
const LOCAL_ROW = "sidebar-session-mock-serial-1";

const NEW_CONNECTION_HOME: Step = { role: "button", name: "New Connection", within: "home-launcher" };
const MANAGE_PROFILES: Step = { role: "button", name: "Manage profiles…" };
const CANCEL: Step = { role: "button", name: "Cancel" };
const CLOSE_SESSION: Step = { role: "button", name: "Close session" };
const HOME: Locator = { role: "heading", name: "Binate" };
const SETTINGS: Step = { role: "button", name: "Settings" };
const CLOSE: Step = { role: "button", name: "Close" };
const SCRIPT: Step = { role: "button", name: "Toggle Script Panel" };
const MORE: Step = { role: "button", name: "More controls" };
const TERMINAL: Locator = { testId: "terminal-container", finding: "F12" };
/** The platform's keyboard twin of a right-click (gh #322). */
const SHIFT_F10 = "{Shift>}{F10}{/Shift}";

export const FEATURES: FeatureEntry[] = [
  // ── Home screen ─────────────────────────────────────────────────────────────
  {
    id: "home.new-connection",
    name: "New Connection dialog",
    area: "home",
    path: [NEW_CONNECTION_HOME],
    target: { role: "heading", name: "New Connection" },
    shortcut: "new_connection",
    maxSteps: 1,
    back: [CANCEL],
    findings: ["F13", "F17"],
  },
  {
    id: "home.recent",
    name: "Reconnect a recent serial connection",
    area: "home",
    path: [{ role: "button", name: /^\/dev\/ttyUSB0/ }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    findings: ["F14", "F25"],
  },
  {
    id: "home.recent-ssh",
    name: "Reconnect a recent SSH connection",
    area: "home",
    path: [{ role: "button", name: /^pi@raspberrypi/ }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    findings: ["F25"],
  },
  {
    id: "home.detected-port",
    name: "Connect a detected port at the default settings",
    area: "home",
    path: [{ role: "button", name: /^\/dev\/ttyUSB1/ }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    covers: [/^\/dev\/ttyACM0/, /^\/dev\/ttyS4/],
    findings: ["F25"],
  },
  {
    id: "home.profile",
    name: "Connect a saved profile",
    area: "home",
    path: [{ role: "button", name: /^Bench GPS/ }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    covers: [/^Modem debug/],
    findings: ["F25"],
  },
  {
    id: "home.manage-profiles",
    name: "Profile manager, from the home screen's saved profiles",
    area: "home",
    path: [MANAGE_PROFILES],
    target: { role: "heading", name: "Connection Profiles" },
    maxSteps: 1,
  },
  {
    id: "home.profile-rename",
    name: "Rename or edit a saved profile",
    area: "home",
    path: [MANAGE_PROFILES, { role: "button", name: "Edit", nth: 0 }],
    target: { role: "textbox", name: "Name" },
    maxSteps: 2,
    findings: ["F13"],
  },
  {
    id: "home.profile-delete",
    name: "Delete a saved profile",
    area: "home",
    path: [MANAGE_PROFILES, { role: "button", name: "Delete", nth: 0 }],
    target: { role: "button", name: "Yes" },
    maxSteps: 2,
    covers: ["No"],
    findings: ["F13"],
  },
  {
    id: "home.refresh",
    name: "Refresh ports and profiles",
    area: "home",
    path: [{ role: "button", name: "Refresh ports and profiles" }],
    target: { calls: "invoke:list_ports" },
    maxSteps: 1,
  },
  {
    id: "home.local-shell",
    name: "Local shell from the home screen",
    area: "home",
    path: [{ role: "button", name: "Local Shell" }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    findings: ["F25"],
  },
  {
    id: "home.local-shell-fresh",
    name: "Local shell from the empty home screen",
    area: "home",
    needsSession: "fresh",
    path: [{ role: "button", name: "Local Shell" }],
    target: TERMINAL,
    maxSteps: 1,
    back: [CLOSE_SESSION],
    returnsTo: HOME,
    findings: ["F25"],
  },
  {
    id: "home.settings",
    name: "Settings, from the home screen",
    area: "home",
    path: [{ role: "button", name: "Settings", within: "home-launcher" }],
    target: { role: "heading", name: "Appearance" },
    shortcut: "open_settings",
    maxSteps: 1,
    back: [CLOSE],
  },
  {
    id: "home.sessions-pane",
    name: "Sessions pane modes, from the home screen",
    area: "home",
    path: [],
    target: { testId: "sidebar-rail", finding: "F12" },
    shortcut: "toggle_sidebar",
    maxSteps: 0,
    mouseGap: "F01",
    back: [{ testId: "sidebar-rail", finding: "F12", action: "dblclick" }],
  },
  {
    id: "home.modbus",
    name: "Modbus client, from the home screen",
    area: "home",
    path: [{ role: "button", name: "Modbus", within: "home-launcher" }],
    target: { role: "tab", name: "Client" },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Modbus Client" }],
    returnsTo: HOME,
  },
  {
    id: "connect.modbus",
    name: "Modbus client, via the dialog's Modbus tab",
    area: "connect",
    path: [NEW_CONNECTION_HOME, { role: "tab", name: "Modbus" }, { role: "button", name: "Open Modbus Panel" }],
    target: { role: "tab", name: "Client" },
    maxSteps: 3,
    back: [{ role: "button", name: "Toggle Modbus Client" }],
    returnsTo: HOME,
  },

  // ── New Connection dialog ───────────────────────────────────────────────────
  {
    id: "connect.serial",
    name: "Serial connection form",
    area: "connect",
    path: [NEW_CONNECTION_HOME],
    target: { role: "combobox", name: "Port" },
    maxSteps: 1,
    back: [CANCEL],
    covers: ["Serial", "Refresh ports", "Baud rate", "Data bits", "Stop bits", "Parity", "Flow control", "Connect"],
  },
  {
    id: "connect.ssh",
    name: "SSH connection form",
    area: "connect",
    path: [NEW_CONNECTION_HOME, { role: "tab", name: "SSH" }],
    target: { role: "textbox", name: "Host" },
    maxSteps: 2,
    back: [CANCEL],
    covers: ["Username", "Identity file"],
  },
  {
    id: "connect.shell",
    name: "Local shell via the dialog",
    area: "connect",
    path: [NEW_CONNECTION_HOME, { role: "tab", name: "Shell" }],
    target: { text: /Opens a local shell session/ },
    maxSteps: 2,
    back: [CANCEL],
  },
  {
    id: "connect.router",
    name: "Router (two-port bridge) form",
    area: "connect",
    path: [NEW_CONNECTION_HOME, { role: "tab", name: "Router" }],
    target: { role: "heading", name: "Port A" },
    maxSteps: 2,
    back: [CANCEL],
    covers: [/Advanced/, "Start routing automatically on connect"],
    findings: ["F13", "F23"],
  },
  {
    id: "connect.profile-load",
    name: "Load a saved profile into the dialog",
    area: "connect",
    path: [NEW_CONNECTION_HOME],
    target: { role: "combobox", name: "Profile" },
    maxSteps: 1,
    back: [CANCEL],
  },
  {
    id: "connect.profile-save",
    name: "Save the dialog's settings as a profile",
    area: "connect",
    path: [
      NEW_CONNECTION_HOME,
      { role: "combobox", name: "Port", action: "select", value: "/dev/ttyUSB0" },
      { role: "button", name: "Save as Profile" },
    ],
    target: { testId: "save-profile-name", finding: "F11" },
    maxSteps: 3,
    // Escape closes the whole dialog (gh #322), so the way back lands on home.
    // The inline Cancel (the first of two) closes only the save field.
    back: [{ role: "button", name: "Cancel", nth: 0 }],
    findings: ["F11", "F13"],
  },

  // ── Session toolbar ─────────────────────────────────────────────────────────
  {
    id: "toolbar.sessions-pane",
    name: "Sessions pane: expanded / rail / hidden",
    area: "sessions",
    needsSession: "serial",
    path: [{ role: "button", name: "Sessions pane: expanded / rail / hidden" }],
    target: { testId: "sidebar-rail", finding: "F12" },
    shortcut: "toggle_sidebar",
    maxSteps: 1,
    back: [
      { role: "button", name: "Sessions pane: expanded / rail / hidden" },
      { role: "button", name: "Sessions pane: expanded / rail / hidden" },
    ],
    findings: ["F18"],
  },
  {
    id: "toolbar.settings",
    name: "Settings",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "heading", name: "Appearance" },
    shortcut: "open_settings",
    maxSteps: 1,
    back: [CLOSE],
  },
  {
    id: "toolbar.modbus",
    name: "Modbus client, from a session",
    area: "modbus",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Modbus Client" }],
    target: { role: "tab", name: "Client" },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Modbus Client" }],
    findings: ["F14"],
  },
  {
    id: "toolbar.break",
    name: "Send break",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Break" }],
    target: { calls: "invoke:send_break" },
    shortcut: "send_break",
    maxSteps: 1,
  },
  {
    id: "toolbar.clear",
    name: "Clear the terminal",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Clear" }],
    target: { calls: "terminal:clear" },
    shortcut: "clear_terminal",
    maxSteps: 1,
  },
  {
    id: "toolbar.send-file",
    name: "Send a file (raw)",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Send File" }],
    target: { calls: "dialog:open" },
    maxSteps: 1,
  },
  {
    id: "toolbar.transfer",
    name: "File transfer (XMODEM / YMODEM / ZMODEM)",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Transfer" }],
    target: { role: "heading", name: "File Transfer" },
    maxSteps: 1,
    back: [CANCEL],
  },
  {
    id: "toolbar.log",
    name: "Start / stop logging",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Log" }],
    target: { calls: "dialog:save" },
    shortcut: "toggle_logging",
    maxSteps: 1,
    findings: ["F18"],
  },
  {
    id: "toolbar.macros",
    name: "Macro list",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Macros" }],
    target: { role: "button", name: "Edit" },
    shortcut: "open_macro_list",
    maxSteps: 1,
    back: [{ role: "button", name: "Macros" }],
  },
  {
    id: "toolbar.macro-editor",
    name: "Macro editor",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Macros" }, { role: "button", name: "Edit" }],
    target: { role: "heading", name: "Macros" },
    maxSteps: 2,
    back: [CLOSE],
  },
  {
    id: "toolbar.dtr",
    name: "Toggle DTR",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "DTR" }],
    target: { calls: "invoke:set_dtr" },
    shortcut: "toggle_dtr",
    maxSteps: 1,
  },
  {
    id: "toolbar.rts",
    name: "Toggle RTS",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "RTS" }],
    target: { calls: "invoke:set_rts" },
    shortcut: "toggle_rts",
    maxSteps: 1,
  },
  {
    id: "toolbar.echo",
    name: "Local echo",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Local Echo" }],
    target: { role: "button", name: "Toggle Local Echo", pressed: true },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Local Echo" }],
    findings: ["F17"],
  },
  {
    id: "toolbar.auto-reconnect",
    name: "Auto-reconnect this session",
    area: "toolbar",
    needsSession: "serial",
    path: [{ role: "button", name: "Auto-reconnect" }],
    target: { calls: "invoke:set_auto_reconnect" },
    maxSteps: 1,
    findings: ["F14", "F17"],
  },
  {
    id: "toolbar.hex",
    name: "Hex view",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Hex View" }],
    target: { testId: "hex-view", finding: "F12" },
    shortcut: "toggle_hex",
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Hex View" }],
  },
  {
    id: "toolbar.decoder",
    name: "Decoder pane",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Decoder Pane" }],
    target: { testId: "decoder-pane", finding: "F12" },
    shortcut: "toggle_decoder",
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Decoder Pane" }],
  },
  {
    id: "toolbar.activity",
    name: "Activity panel",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Activity Panel" }],
    target: { role: "checkbox", name: "All sessions" },
    shortcut: "toggle_activity",
    maxSteps: 1,
    back: [{ role: "button", name: "Close activity panel" }],
    covers: ["Export activity log"],
  },
  {
    id: "toolbar.script",
    name: "Script panel",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT],
    target: { role: "button", name: "Open…" },
    shortcut: "toggle_script",
    maxSteps: 1,
    back: [SCRIPT],
    covers: [/^Pause script/, /^Step/, /^Stop script/],
    findings: ["F14", "F15"],
  },

  // ── Toolbar overflow (⋯) ────────────────────────────────────────────────────
  {
    id: "overflow.font-size",
    name: "Font size stepper",
    area: "overflow",
    needsSession: "serial",
    path: [MORE],
    target: { role: "button", name: "Increase Font Size" },
    maxSteps: 1,
    covers: ["Decrease Font Size"],
    findings: ["F17"],
  },
  {
    id: "overflow.line-ending",
    name: "Line ending mode",
    area: "overflow",
    needsSession: "serial",
    path: [MORE],
    target: { role: "combobox", name: "Line ending mode" },
    maxSteps: 1,
    findings: ["F14", "F17"],
  },
  {
    id: "overflow.log-format",
    name: "Log format",
    area: "overflow",
    needsSession: "serial",
    path: [MORE],
    target: { role: "combobox", name: "Log format" },
    maxSteps: 1,
  },

  // ── Panes ───────────────────────────────────────────────────────────────────
  {
    id: "hex.clear",
    name: "Clear the hex view",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Hex View" }, { role: "button", name: "Clear hex view" }],
    target: { calls: "invoke:hex_clear" },
    maxSteps: 2,
  },
  {
    id: "hex.autoscroll",
    name: "Hex view auto-scroll",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Hex View" }],
    target: { role: "button", name: "Auto-scroll", pressed: true, within: "hex-view" },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Hex View" }],
    findings: ["F13"],
  },
  {
    id: "decoder.search",
    name: "Search decoded messages",
    area: "panes",
    needsSession: "serial",
    path: [{ role: "button", name: "Toggle Decoder Pane" }],
    target: { testId: "decoder-search", finding: "F11" },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Decoder Pane" }],
    covers: ["Clear messages"],
    findings: ["F11", "F13"],
  },
  {
    id: "panes.splitter",
    name: "Resize terminal vs side panes",
    area: "panes",
    needsSession: "serial",
    path: [
      { role: "button", name: "Toggle Hex View" },
      { role: "separator", name: "Resize the terminal and side panels", action: "focus" },
    ],
    target: { role: "separator", name: "Resize the terminal and side panels" },
    maxSteps: 2,
    back: [{ role: "button", name: "Toggle Hex View" }],
  },
  {
    id: "sessions.resize",
    name: "Resize the sessions pane",
    area: "sessions",
    needsSession: "serial",
    path: [{ role: "separator", name: "Drag to resize the sessions pane", action: "focus" }],
    target: { role: "separator", name: "Drag to resize the sessions pane" },
    maxSteps: 1,
  },

  // ── Script panel and batch runs ─────────────────────────────────────────────
  {
    id: "script.open",
    name: "Open a script",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT, { role: "button", name: "Open…" }],
    target: { calls: "dialog:open" },
    maxSteps: 2,
    findings: ["F15"],
  },
  {
    id: "script.run",
    name: "Run / pause / step / stop a script",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT],
    target: { role: "button", name: "Run", within: "script-toolbar" },
    maxSteps: 1,
    back: [SCRIPT],
    findings: ["F13", "F15"],
  },
  {
    id: "script.log-options",
    name: "Script log: save, copy, clear, layout",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT, { role: "button", name: "Log options" }],
    target: { role: "button", name: /^Save log/ },
    maxSteps: 2,
    back: [SCRIPT],
    findings: ["F15"],
  },
  {
    id: "script.splitter",
    name: "Resize the script panel",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT, { role: "separator", name: "Drag to resize script panel", action: "focus" }],
    target: { role: "separator", name: "Drag to resize script panel" },
    maxSteps: 2,
    back: [SCRIPT],
  },
  {
    id: "batch.list",
    name: "Batch script list",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT],
    target: { role: "button", name: "Open a folder to get started" },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle script list sidebar" }],
    returnsTo: { role: "button", name: "Open…" },
    covers: ["Rescan folder", "Close options", /^Inter-script delay/],
    findings: ["F18"],
  },
  {
    id: "batch.open-folder",
    name: "Open a folder of scripts",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT, { role: "button", name: "Open a folder to get started" }],
    target: { calls: "dialog:open" },
    maxSteps: 2,
  },
  {
    id: "batch.run",
    name: "Run selected scripts as a batch",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT],
    target: { role: "button", name: "Run", within: "batch-toolbar" },
    maxSteps: 1,
    back: [SCRIPT],
    findings: ["F13"],
  },
  {
    id: "batch.options",
    name: "Batch options (stop on failure, delay)",
    area: "script",
    needsSession: "serial",
    path: [SCRIPT, { role: "button", name: "Batch options" }],
    target: { role: "checkbox", name: "Stop on first failure" },
    maxSteps: 2,
    back: [{ role: "button", name: "Close options" }],
    returnsTo: { role: "button", name: "Batch options" },
    findings: ["F04"],
  },

  // ── Sessions pane ───────────────────────────────────────────────────────────
  {
    id: "sessions.new-connection",
    name: "New Connection from the sessions pane",
    area: "sessions",
    needsSession: "serial",
    path: [{ role: "button", name: "New Connection" }],
    target: { role: "heading", name: "New Connection" },
    shortcut: "new_connection",
    maxSteps: 1,
    back: [CANCEL],
    findings: ["F13", "F17"],
  },
  {
    id: "sessions.close",
    name: "Close a session",
    area: "sessions",
    needsSession: "serial",
    path: [CLOSE_SESSION],
    target: HOME,
    shortcut: "close_session",
    maxSteps: 1,
    oneWay: "Closing a session ends the screen it was on; it must land on the home launcher, not a blank pane.",
    returnsTo: HOME,
    findings: ["F13"],
  },
  {
    id: "sessions.select",
    name: "Switch to another session",
    area: "sessions",
    needsSession: "external",
    path: [{ testId: EXTERNAL_ROW, finding: "F05" }],
    target: { role: "heading", name: "External session" },
    shortcut: "next_session",
    maxSteps: 1,
    back: [{ testId: LOCAL_ROW, finding: "F05" }],
  },
  {
    id: "sessions.context-menu",
    name: "Session context menu",
    area: "sessions",
    needsSession: "serial",
    path: [{ testId: LOCAL_ROW, finding: "F05", action: "contextmenu", keys: SHIFT_F10 }],
    target: { role: "menu", name: "/dev/ttyUSB0" },
    maxSteps: 1,
  },
  {
    id: "sessions.save-profile",
    name: "Save a session as a profile",
    area: "sessions",
    needsSession: "serial",
    path: [
      { testId: LOCAL_ROW, finding: "F05", action: "contextmenu", keys: SHIFT_F10 },
      { role: "menuitem", name: "Save as Profile" },
    ],
    target: { role: "textbox", name: "Profile name" },
    maxSteps: 2,
  },

  // ── External sessions ───────────────────────────────────────────────────────
  {
    id: "external.take-control",
    name: "Take control of an external session",
    area: "external",
    needsSession: "external",
    path: [{ testId: EXTERNAL_ROW, finding: "F05" }, { role: "button", name: "Take control" }],
    target: { role: "button", name: "Release control" },
    maxSteps: 2,
    back: [{ role: "button", name: "Release control" }],
    returnsTo: { role: "button", name: "Take control" },
    covers: ["Send", "Break", "Hex"],
    findings: ["F11"],
  },
  {
    id: "external.end",
    name: "End an external session",
    area: "external",
    needsSession: "external",
    path: [
      { testId: EXTERNAL_ROW, finding: "F05" },
      { role: "button", name: "Take control" },
      { role: "button", name: "End session…" },
    ],
    target: { role: "button", name: "End it" },
    maxSteps: 3,
    back: [CANCEL],
    returnsTo: { role: "button", name: "End session…" },
  },

  // ── Settings ────────────────────────────────────────────────────────────────
  {
    id: "settings.theme",
    name: "Theme mode and named themes",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Theme mode" },
    maxSteps: 1,
    back: [CLOSE],
    covers: ["Dark theme", "Light theme"],
  },
  {
    id: "settings.language",
    name: "UI language",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Language" },
    maxSteps: 1,
    back: [CLOSE],
  },
  {
    id: "settings.font",
    name: "Terminal font family and size",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Font Family" },
    maxSteps: 1,
    back: [CLOSE],
    covers: ["Font Size"],
    findings: ["F14", "F17"],
  },
  {
    id: "settings.layout",
    name: "Session layout: sidebar or tabs",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Session Layout" },
    maxSteps: 1,
    back: [CLOSE],
  },
  {
    id: "settings.terminal",
    name: "Terminal defaults: line ending, echo, scrollback",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Line Ending" },
    maxSteps: 1,
    back: [CLOSE],
    covers: ["Local Echo", "Echo TX as gray", "Scrollback Lines"],
    findings: ["F14", "F17"],
  },
  {
    id: "settings.serial-defaults",
    name: "Default serial config and auto-reconnect",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "combobox", name: "Baud Rate" },
    maxSteps: 1,
    back: [CLOSE],
    covers: ["Data Bits", "Stop Bits", "Parity", "Flow Control", "Auto-reconnect new sessions"],
    findings: ["F17"],
  },
  {
    id: "settings.hex-colors",
    name: "Hex view colour rules",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS, { role: "button", name: "Add Rule" }],
    target: { testId: "hex-color-rule-0", finding: "F11" },
    maxSteps: 2,
    back: [CLOSE],
  },
  {
    id: "settings.plugins",
    name: "Import a decoder plugin",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS, { role: "button", name: "Import…", nth: 0 }],
    target: { calls: "dialog:open" },
    maxSteps: 2,
    findings: ["F13"],
  },
  {
    id: "settings.dictionaries",
    name: "Import a protocol dictionary",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS, { role: "button", name: "Import…", nth: 1 }],
    target: { calls: "dialog:open" },
    maxSteps: 2,
    findings: ["F13"],
  },
  {
    id: "settings.keybindings",
    name: "Rebind a keyboard shortcut",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS, { role: "button", name: "Cmd+Shift+H" }],
    target: { role: "button", name: "Press keys…" },
    maxSteps: 2,
    returnsTo: { role: "heading", name: "Keyboard Shortcuts" },
    covers: [/^(Cmd|Ctrl)\+/, "Unbound", /^Reset to default: /],
    findings: ["F19", "F24"],
  },
  {
    id: "settings.reset",
    name: "Reset all settings to defaults",
    area: "settings",
    needsSession: "serial",
    path: [SETTINGS],
    target: { role: "button", name: "Reset to Defaults" },
    maxSteps: 1,
    back: [CLOSE],
    findings: ["F24"],
  },

  // ── Tabs layout ─────────────────────────────────────────────────────────────
  {
    id: "tabs.select",
    name: "Switch session by tab",
    area: "tabs",
    needsSession: "tabs",
    path: [{ testId: "tab-mock-serial-2", finding: "F05" }],
    target: { text: /^\/dev\/ttyUSB1 @/, within: "status-bar" },
    shortcut: "next_session",
    maxSteps: 1,
    back: [{ testId: "tab-mock-serial-1", finding: "F05" }],
  },
  {
    id: "tabs.rename",
    name: "Rename a session",
    area: "tabs",
    needsSession: "tabs",
    path: [{ testId: "tab-mock-serial-1", finding: "F05", action: "dblclick", keys: "{F2}" }],
    target: { testId: "tab-rename-input-mock-serial-1", finding: "F11" },
    maxSteps: 1,
  },
  {
    id: "tabs.context-menu",
    name: "Tab context menu (rename, close)",
    area: "tabs",
    needsSession: "tabs",
    path: [{ testId: "tab-mock-serial-1", finding: "F05", action: "contextmenu", keys: SHIFT_F10 }],
    target: { role: "menuitem", name: "Rename" },
    maxSteps: 1,
  },
  {
    id: "tabs.save-profile",
    name: "Save a tab's session as a profile",
    area: "tabs",
    needsSession: "tabs",
    path: [
      { testId: "tab-mock-serial-1", finding: "F05", action: "contextmenu", keys: SHIFT_F10 },
      { role: "menuitem", name: "Save as Profile" },
    ],
    target: { role: "textbox", name: "Profile name" },
    maxSteps: 2,
  },
  {
    id: "tabs.new-connection",
    name: "New Connection from the tab strip",
    area: "tabs",
    needsSession: "tabs",
    path: [{ role: "button", name: "New Connection", within: "tab-strip" }],
    target: { role: "heading", name: "New Connection" },
    shortcut: "new_connection",
    maxSteps: 1,
    back: [CANCEL],
    findings: ["F13", "F17"],
  },
  {
    id: "tabs.close",
    name: "Close a session from its tab",
    area: "tabs",
    needsSession: "tabs",
    path: [{ role: "button", name: "Close session", nth: 0 }],
    target: { text: /^\/dev\/ttyUSB1 @/, within: "status-bar" },
    maxSteps: 1,
    oneWay: "Closing a tab ends that session; it must land on the remaining one.",
    returnsTo: { text: /^\/dev\/ttyUSB1 @/, within: "status-bar" },
    findings: ["F13"],
  },

  // ── Shell / SSH sessions ────────────────────────────────────────────────────
  {
    id: "shell.clear",
    name: "Clear a shell session's terminal",
    area: "toolbar",
    needsSession: "shell",
    path: [{ role: "button", name: "Clear" }],
    target: { calls: "terminal:clear" },
    shortcut: "clear_terminal",
    maxSteps: 1,
  },
  {
    id: "shell.log",
    name: "Log a shell session",
    area: "toolbar",
    needsSession: "shell",
    path: [{ role: "button", name: "Log" }],
    target: { calls: "dialog:save" },
    shortcut: "toggle_logging",
    maxSteps: 1,
  },
  {
    id: "shell.macros",
    name: "Macros in a shell session",
    area: "toolbar",
    needsSession: "shell",
    path: [{ role: "button", name: "Macros" }],
    target: { role: "button", name: "Edit" },
    shortcut: "open_macro_list",
    maxSteps: 1,
    back: [{ role: "button", name: "Macros" }],
  },

  // ── Router ──────────────────────────────────────────────────────────────────
  {
    id: "router.pause",
    name: "Pause forwarding",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Pause" }],
    target: { calls: "invoke:router_pause" },
    maxSteps: 1,
  },
  {
    id: "router.resume",
    name: "Resume forwarding",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Resume" }],
    target: { calls: "invoke:router_resume" },
    maxSteps: 1,
  },
  {
    id: "router.stop",
    name: "Stop the router",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Stop" }],
    target: { calls: "invoke:router_stop" },
    maxSteps: 1,
  },
  {
    id: "router.clear",
    name: "Clear the traffic log",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Clear" }],
    target: { calls: "invoke:router_clear" },
    maxSteps: 1,
  },
  {
    id: "router.emergency-stop",
    name: "Emergency stop",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Emergency Stop" }],
    target: { calls: "invoke:router_emergency_stop" },
    maxSteps: 1,
  },
  {
    id: "router.hex",
    name: "Router hex view",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Toggle Hex View" }],
    target: { role: "button", name: "Toggle Hex View", pressed: true },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Hex View" }],
  },
  {
    id: "router.decoder",
    name: "Router decoder view",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Toggle Decoder" }],
    target: { role: "button", name: "Toggle Decoder", pressed: true },
    maxSteps: 1,
    back: [{ role: "button", name: "Toggle Decoder" }],
    findings: ["F14"],
  },
  {
    id: "router.log",
    name: "Log router traffic",
    area: "router",
    needsSession: "router",
    path: [{ role: "button", name: "Log" }],
    target: { calls: "dialog:save" },
    shortcut: "toggle_logging",
    maxSteps: 1,
  },
  {
    id: "router.search",
    name: "Search / filter router traffic",
    area: "router",
    needsSession: "router",
    path: [],
    target: { testId: "router-search", finding: "F11" },
    maxSteps: 0,
    covers: [/^Auto-scroll on/, "Both", "A→B", "B→A"],
    // Search sits on the router screen itself — no step needed.
    findings: ["F11"],
  },

  // ── Modbus ──────────────────────────────────────────────────────────────────
  {
    id: "modbus.client",
    name: "Modbus client: read, write, poll",
    area: "modbus",
    needsSession: "modbus",
    path: [{ role: "tab", name: "Client" }],
    target: { role: "button", name: "Read" },
    maxSteps: 1,
    covers: ["Start Poll", "Function", "Type", "Word Order", "Address Base", "Unit ID", "Address", "Quantity", "Poll (ms)"],
    findings: ["F11", "F22"],
  },
  {
    id: "modbus.frame-log",
    name: "Modbus raw frame log",
    area: "modbus",
    needsSession: "modbus",
    path: [],
    target: { role: "button", name: "Toggle field details" },
    maxSteps: 0,
    covers: ["Clear log"],
  },
  {
    id: "modbus.disconnect",
    name: "Disconnect a Modbus client",
    area: "modbus",
    needsSession: "modbus",
    path: [{ role: "button", name: "Disconnect this session" }],
    target: { calls: "invoke:modbus_disconnect" },
    maxSteps: 1,
  },
  {
    id: "modbus.server",
    name: "Modbus server / simulator",
    area: "modbus",
    needsSession: "modbus",
    path: [{ role: "tab", name: "Server / Simulator" }],
    target: { role: "tab", name: "Server / Simulator", selected: true },
    maxSteps: 1,
    back: [{ role: "tab", name: "Client" }],
    returnsTo: { role: "button", name: "Read" },
    findings: ["F22"],
  },
];

/**
 * Shortcuts with no feature entry, and why. The coverage test fails on any
 * `KEY_ACTIONS` id that is neither here nor some entry's `shortcut`, so a new
 * shortcut has to say what it reaches.
 */
export const UNMAPPED_SHORTCUTS: Record<string, string> = {
  prev_session: "Mirror of next_session (sessions.select / tabs.select).",
  send_file: "Ships unbound; toolbar.send-file is the control.",
  cycle_line_ending: "Cycles the value in place; overflow.line-ending is the control.",
  ...Object.fromEntries(
    [1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => [
      `run_macro_${n}`,
      "Runs the macro assigned to that slot; toolbar.macros is the visible list.",
    ]),
  ),
};

export type FindingId =
  | "F01" | "F02" | "F03" | "F04" | "F05" | "F06" | "F07" | "F08" | "F09" | "F10"
  | "F11" | "F12" | "F13" | "F14" | "F15" | "F16" | "F17" | "F18" | "F19" | "F22"
  | "F23" | "F24" | "F25";

export type FindingKind =
  | "buried"
  | "shortcut-only"
  | "mouse-only"
  | "dead-end"
  | "dead"
  | "duplicate"
  | "naming"
  | "unnamed"
  | "trap";

export interface Finding {
  title: string;
  kind: FindingKind;
  followUp: boolean;
  /** The change that fixed it. A fixed finding stays here, and in the doc, as
   *  the record; the test fails if any entry still cites it. */
  fixedBy?: string;
}

/** One-line index of the review. The write-up is in docs/FeatureMap.md. */
export const FINDINGS: Record<FindingId, Finding> = {
  F01: { title: "Home screen renders no toolbar: the sessions-pane modes are shortcut-only there (Settings got a button in #342)", kind: "shortcut-only", followUp: true },
  F02: { title: "Modbus from home is three steps through a dialog tab that only points elsewhere", kind: "buried", followUp: false, fixedBy: "#342" },
  F03: { title: "Modal dialogs ignore Escape and don't manage focus", kind: "dead-end", followUp: false, fixedBy: "#322" },
  F04: { title: "The batch-options popover ignores Escape (the macro list's half was fixed by #322)", kind: "dead-end", followUp: true },
  F05: { title: "Session rows and tabs have no role: Tab stops since #322, but not a list or tablist", kind: "unnamed", followUp: true },
  F06: { title: "Context menus and tab rename are pointer-only", kind: "mouse-only", followUp: false, fixedBy: "#322" },
  F07: { title: "Sessions-pane resizer is not focusable or keyboard-operable", kind: "mouse-only", followUp: false, fixedBy: "#322" },
  F08: { title: "ProfileManager is never mounted; profiles can't be renamed or deleted", kind: "dead", followUp: false, fixedBy: "#340" },
  F09: { title: "The reconnect shortcut is bound and rebindable but does nothing", kind: "dead", followUp: false, fixedBy: "#341" },
  F10: { title: "Hex view advertises a ⌘F search that doesn't exist", kind: "dead", followUp: false, fixedBy: "#341" },
  F11: { title: "Inputs and selects named only by placeholder, or not at all", kind: "unnamed", followUp: true },
  F12: { title: "Panes have no role or name (hex, decoder, rail, terminal, tab strip)", kind: "unnamed", followUp: true },
  F13: { title: "Same accessible name for different controls on one screen", kind: "naming", followUp: true },
  F14: { title: "Inconsistent names for the same thing across screens", kind: "naming", followUp: true },
  F15: { title: "Script panel shortcuts are hard-coded ⌘ glyphs outside the keybinding system", kind: "naming", followUp: true },
  F16: { title: "The one-click Local Shell disappears once the home screen has anything to list", kind: "buried", followUp: false, fixedBy: "#342" },
  F17: { title: "Duplicate entry points (by design) whose names don't line up", kind: "duplicate", followUp: false },
  F18: { title: "Toggles styled as active without aria-pressed (script list, sessions pane, Log)", kind: "naming", followUp: true },
  F19: { title: "Shortcut buttons in Settings are named by key combo only", kind: "unnamed", followUp: true },
  F22: { title: "Modbus Client/Server tabs have no tabpanel or arrow-key handling", kind: "naming", followUp: false },
  F23: { title: "A router session costs five interactions every time until it is a recent", kind: "buried", followUp: false },
  F24: { title: "Settings is one long scroll; reaching its end by keyboard costs ~55 Tab presses", kind: "buried", followUp: true },
  F25: { title: "The terminal is a keyboard trap: once focused, Tab goes to the device", kind: "trap", followUp: true },
};
