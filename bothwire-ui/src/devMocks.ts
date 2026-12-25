// Browser dev mode (gh #246).
//
// The frontend cannot run without the Rust backend: every `invoke()` throws the
// moment `window.__TAURI_INTERNALS__` is absent, so `npm run dev` in a plain
// browser never renders past mount. That made a full `tauri build --debug`
// (a 240 MB binary) the price of looking at *any* visual change, which is why
// the gh #232 audit was done against frozen screenshots instead of a live app.
//
// This module answers the boot-path commands with fixture data so the UI paints
// in an ordinary browser with hot reload.
//
// Scope discipline — this is a *design and layout* loop, not a backend
// simulator. Anything whose behaviour depends on real serial timing still
// belongs in the `tauri-driver` e2e suite. The mock's job is to make the UI
// paintable and its states reachable, nothing more. When a command it doesn't
// know is invoked it warns and returns a shape-plausible empty value rather
// than pretending to implement it.
//
// It must never ship: `main.tsx` imports it dynamically behind
// `import.meta.env.DEV`, which Vite folds to `false` in a production build, so
// the branch and this whole module are dropped from the bundle. There is a test
// asserting exactly that — see `src/__tests__/devMocks.test.ts`.

import { mockIPC } from "@tauri-apps/api/mocks";
// The same scenario files the pty replayer plays (gh #281). Imported as text so
// the browser loop and `e2e/virtual-serial.py` are driven by one source — a
// generator implemented twice would drift, and then "what NMEA looks like"
// would depend on which runtime you asked.
import nmeaScenario from "../scenarios/nmea.scn?raw";
import atScenario from "../scenarios/at.scn?raw";
import modbusScenario from "../scenarios/modbus-rtu.scn?raw";
import chattyScenario from "../scenarios/chatty.scn?raw";
import { emit } from "@tauri-apps/api/event";
import type { AppSettings } from "./components/SettingsPanel";

/** A row as `list_sessions` returns it (mirrors `utils/sessions.ts`). */
interface BackendSession {
  id: string;
  sessionType?: string;
  name?: string;
  port?: string;
  baud?: number;
  connected?: boolean;
  clientCount?: number;
  folder?: { path: string; label: string; host?: string };
}

/** A row as `discover_external_sessions` returns it (mirrors gh #186). */
interface ExternalSessionRow {
  id: string;
  socket: string;
  port: string;
  connected: boolean;
  host: string;
  pid?: number | null;
  bytes_sent: number;
  bytes_received: number;
  clients: number;
  unresponsive: boolean;
  run_active: boolean;
}

interface ModbusClientListEntry {
  id: string;
  name?: string;
  config?: {
    transportType?: string;
    serialPort?: string;
    serialConfig?: { baud_rate?: number };
    tcpHost?: string;
    tcpPort?: number;
  };
  connected?: boolean;
}

interface ModbusServerListEntry {
  id: string;
  name?: string;
  bindAddress?: string;
  running?: boolean;
}

interface PortInfo {
  path: string;
  description?: string;
}

export type FixtureName = "empty" | "fresh" | "serial" | "external" | "modbus";

export type ScenarioName = "nmea" | "at" | "modbus-rtu" | "chatty";

const SCENARIOS: Record<ScenarioName, string> = {
  nmea: nmeaScenario,
  at: atScenario,
  "modbus-rtu": modbusScenario,
  chatty: chattyScenario,
};

/** One emission or pause from a scenario file. */
type Step = { kind: "bytes"; data: string } | { kind: "delay"; ms: number };

/**
 * Parse a `.scn` file. Mirrors `parse_scenario` in e2e/virtual-serial.py —
 * the format is five directives precisely so two small parsers can't disagree.
 *
 * Bytes reach the terminal as a string because that is what the `serial-rx`
 * event carries; `@hex` bytes are mapped through Latin-1 so each byte survives
 * as one code unit rather than being mangled by UTF-8 decoding.
 */
export function parseScenario(text: string): { steps: Step[]; repeatAt: number | null } {
  const steps: Step[] = [];
  let repeatAt: number | null = null;
  for (const raw of text.split("\n")) {
    const line = raw.replace(/\r$/, "");
    if (!line || line.trimStart().startsWith("#")) continue;
    if (line.startsWith("@rate ")) continue; // pacing is the pty replayer's job
    else if (line.startsWith("@delay ")) steps.push({ kind: "delay", ms: Number(line.slice(7).trim()) });
    else if (line.startsWith("@hex ")) {
      const data = line
        .slice(5)
        .trim()
        .split(/\s+/)
        .map((h) => String.fromCharCode(parseInt(h, 16)))
        .join("");
      steps.push({ kind: "bytes", data });
    } else if (line === "@repeat") repeatAt = steps.length;
    else if (line.startsWith(">")) steps.push({ kind: "bytes", data: line.slice(1) + "\r\n" });
  }
  return { steps, repeatAt };
}

/**
 * Settings defaults, kept in step with `impl Default for AppSettings` in
 * `src-tauri/src/settings.rs`. If a default changes there and not here the
 * browser loop quietly stops matching the app — worth a glance when touching
 * either side.
 */
const DEFAULT_SETTINGS: AppSettings = {
  font_size: 14,
  font_family: "JetBrains Mono",
  line_ending: "cr_to_crlf",
  local_echo: false,
  echo_tx_gray: false,
  scrollback: 10000,
  theme: "dark",
  auto_reconnect: false,
  mode: "dark",
  theme_light: "light",
  theme_dark: "dark",
  language: "en",
  sidebar_mode: "expanded",
  sidebar_width: 220,
  layout: "sidebar",
  show_hex_view: false,
  show_decoder: false,
  show_script: false,
  // gh #230 / gh #238. `0` means "unset" for the two pane sizes — the same
  // value `impl Default for AppSettings` uses, so a fixture session starts with
  // the app's own defaults rather than a size this file invented.
  show_activity: false,
  terminal_pane_width: 0,
  script_panel_height: 0,
  default_baud: 115200,
  default_data_bits: 8,
  default_stop_bits: 1,
  default_parity: "none",
  default_flow_control: "none",
  hex_color_rules: [],
  keybindings: {},
};

/** Ports offered by `list_ports` in every fixture — two real-looking adapters. */
const PORTS: PortInfo[] = [
  { path: "/dev/ttyUSB0", description: "Quad RS232-HS" },
  { path: "/dev/ttyUSB1", description: "FT232R USB UART" },
  { path: "/dev/ttyACM0", description: "nRF52840 DK" },
];

interface Fixture {
  label: string;
  sessions: BackendSession[];
  external: ExternalSessionRow[];
  modbusClients: ModbusClientListEntry[];
  modbusServers: ModbusServerListEntry[];
  /** Settings overrides layered on DEFAULT_SETTINGS — e.g. panes open. */
  settings?: Partial<AppSettings>;
  /** Ports `list_ports` reports. Omitted means the usual three adapters. */
  ports?: PortInfo[];
  /** Profiles `profile_list` reports (gh #240). */
  profiles?: ProfileRow[];
}

/** A row as `profile_list` returns it (mirrors `ProfileManager`). */
interface ProfileRow {
  id: string;
  name: string;
  port: string;
  baud_rate: number;
  data_bits: number;
  stop_bits: number;
  parity: string;
  flow_control: string;
  last_used: string | null;
}

/** Saved profiles offered wherever a fixture doesn't say otherwise. */
const PROFILES: ProfileRow[] = [
  {
    id: "mock-profile-1",
    name: "Bench GPS",
    port: "/dev/ttyUSB1",
    baud_rate: 9600,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
    last_used: null,
  },
  {
    id: "mock-profile-2",
    name: "Modem debug",
    port: "/dev/ttyACM0",
    baud_rate: 115200,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
    last_used: null,
  },
];

/**
 * The states worth designing against. Each is one `?fixture=` away, so the
 * screens the gh #232 issues describe can be opened without hardware.
 */
const FIXTURES: Record<FixtureName, Fixture> = {
  // The home launcher with something to offer (gh #240): history, attached
  // ports and saved profiles, which is what it looks like after first use.
  empty: {
    label: "No sessions — the home launcher, populated",
    sessions: [],
    external: [],
    modbusClients: [],
    modbusServers: [],
    settings: {
      recent_connections: [
        {
          kind: "serial",
          label: "/dev/ttyUSB0",
          port: "/dev/ttyUSB0",
          baud_rate: 115200,
          data_bits: 8,
          stop_bits: 1,
          parity: "none",
          flow_control: "none",
          last_used: new Date(Date.now() - 4 * 60_000).toISOString(),
        },
        {
          kind: "ssh",
          label: "pi@raspberrypi",
          host: "raspberrypi",
          ssh_port: 22,
          username: "pi",
          last_used: new Date(Date.now() - 3 * 3_600_000).toISOString(),
        },
        {
          kind: "serial",
          label: "/dev/ttyS4",
          port: "/dev/ttyS4",
          baud_rate: 9600,
          data_bits: 8,
          stop_bits: 1,
          parity: "even",
          flow_control: "none",
          last_used: new Date(Date.now() - 2 * 86_400_000).toISOString(),
        },
      ],
    },
  },

  // First launch: no history, nothing plugged in, nothing saved. Its own
  // fixture because "three empty containers" and "guidance" are different
  // screens, and only one of them is right (gh #240).
  fresh: {
    label: "First launch — no ports, no profiles, no history",
    sessions: [],
    external: [],
    modbusClients: [],
    modbusServers: [],
    ports: [],
    profiles: [],
  },

  // One connected serial session with hex + decoder open: the dense screen
  // where gh #235 (decoder toolbar clipping) and gh #239 (toolbar wrap) live.
  serial: {
    label: "One connected serial session, hex + decoder open",
    sessions: [
      {
        id: "mock-serial-1",
        sessionType: "serial",
        port: "/dev/ttyUSB0",
        baud: 115200,
        connected: true,
        clientCount: 0,
      },
    ],
    external: [],
    modbusClients: [],
    modbusServers: [],
    settings: { show_hex_view: true, show_decoder: true },
  },

  // A local session plus one owned by another process (gh #186): read-only row,
  // badge, ExternalSessionPane instead of a terminal.
  external: {
    label: "One local session + one owned by another process",
    sessions: [
      {
        id: "mock-serial-1",
        sessionType: "serial",
        port: "/dev/ttyUSB0",
        baud: 115200,
        connected: true,
        clientCount: 1,
      },
    ],
    external: [
      {
        id: "7f3a1c92-0e4d-4b8a-9f21-6d0c5e8a4b13",
        socket: "/tmp/bothwire-7f3a1c92-0e4d-4b8a-9f21-6d0c5e8a4b13.sock",
        port: "/dev/ttyUSB1",
        connected: true,
        host: "direct",
        pid: 48213,
        bytes_sent: 1024,
        bytes_received: 8192,
        clients: 0,
        unresponsive: false,
        run_active: false,
      },
    ],
    modbusClients: [],
    modbusServers: [],
  },

  // Modbus client + server as first-class sessions (gh #191).
  modbus: {
    label: "Modbus client + server sessions",
    sessions: [],
    external: [],
    modbusClients: [
      {
        id: "mock-modbus-client-1",
        name: "Bench DUT",
        config: {
          transportType: "SerialRtu",
          serialPort: "/dev/ttyUSB0",
          serialConfig: { baud_rate: 19200 },
        },
        connected: true,
      },
    ],
    modbusServers: [
      {
        id: "mock-modbus-server-1",
        name: "Simulator",
        bindAddress: "127.0.0.1:5020",
        running: true,
      },
    ],
  },
};

/** Query param wins (shareable link), then last choice, then `serial`. */
function initialFixture(): FixtureName {
  const fromQuery = new URLSearchParams(window.location.search).get("fixture");
  const stored = localStorage.getItem("bothwire-dev-fixture");
  const candidate = fromQuery ?? stored ?? "serial";
  return candidate in FIXTURES ? (candidate as FixtureName) : "serial";
}

/**
 * Commands with no fixture behaviour still have to return something the caller
 * can use. A list-shaped name gets `[]` because call sites `.map()` over the
 * result; everything else gets `null`. Guessing wrong here surfaces as a
 * TypeError in the console, which is the intended signal to add a real handler.
 */
function isListCommand(cmd: string): boolean {
  return /(^list_|_list$|_log$|_dictionaries$|_profiles$|_rules$)/.test(cmd);
}

let activeFixture: FixtureName = "serial";
let settings: AppSettings = DEFAULT_SETTINGS;
/** Commands already warned about, so one unhandled call isn't logged forever. */
const warned = new Set<string>();

function currentFixture(): Fixture {
  return FIXTURES[activeFixture];
}

/** Reset mutable mock state to the fixture's starting point. */
function loadFixture(name: FixtureName) {
  activeFixture = name;
  settings = { ...DEFAULT_SETTINGS, ...(FIXTURES[name].settings ?? {}) };
  localStorage.setItem("bothwire-dev-fixture", name);
}

type Handler = (args: Record<string, unknown>) => unknown;

const HANDLERS: Record<string, Handler> = {
  // ── Settings ──────────────────────────────────────────────────────────────
  get_settings: () => settings,
  get_config_problems: () => [],
  update_settings: (args) => {
    // `update_settings` replaces the whole struct (see CLAUDE.md / gh #193),
    // so mirror that: take what was sent rather than merging, or the mock
    // would hide exactly the clobbering bug that rule exists to prevent.
    settings = (args.newSettings as AppSettings) ?? settings;
    void emit("settings-changed", { ...settings, origin: args.origin });
    return null;
  },
  reset_settings: () => {
    settings = { ...DEFAULT_SETTINGS };
    void emit("settings-changed", settings);
    return settings;
  },

  // ── Sessions ──────────────────────────────────────────────────────────────
  list_sessions: () => currentFixture().sessions,
  // `DiscoveryResult`'s shape (utils/externalSessions.ts), not a bare array:
  // App reads `.sessions`, so an array here silently showed no external row
  // in the `external` fixture (found by the gh #324 feature-map walk).
  discover_external_sessions: () => ({ sessions: currentFixture().external, reaped: [] }),
  modbus_sessions_list: () => currentFixture().modbusClients,
  modbus_server_status: () => currentFixture().modbusServers,
  select_session: () => null,
  close_session: (args) => {
    const id = args.sessionId as string;
    const f = currentFixture();
    f.sessions = f.sessions.filter((s) => s.id !== id);
    void emit("sessions-changed", f.sessions);
    return null;
  },

  // ── Serial I/O ────────────────────────────────────────────────────────────
  list_ports: () => currentFixture().ports ?? PORTS,
  profile_list: () => currentFixture().profiles ?? PROFILES,
  get_auto_reconnect: () => settings.auto_reconnect ?? false,
  log_status: () => ({ active: false, path: null }),
  set_auto_reconnect: () => null,
  reconnect_session: () => null,
  set_dtr: () => null,
  set_rts: () => null,
  send_break: () => null,
  hex_clear: () => null,
  decoder_clear: () => null,
  router_decoder_clear: () => null,
  resize_terminal: () => null,
  report_folder: (args) => {
    const f = currentFixture();
    const session = f.sessions.find((s) => s.id === args.sessionId);
    if (session?.sessionType === "shell" || session?.sessionType === "ssh") {
      const path = String(args.path);
      session.folder = { path, label: path, host: (args.host as string) || undefined };
      void emit("sessions-changed", f.sessions);
    }
    return null;
  },
  modem_status: () => ({ cts: true, dsr: true, dcd: false, ri: false }),

  // Echo what was typed back as RX. A real device may or may not echo, but a
  // terminal that swallows every keystroke reads as broken and makes the
  // browser loop useless for anything terminal-shaped.
  send_data: (args) => {
    const data = String(args.data ?? "");
    const sessionId = (args.sessionId as string) ?? currentFixture().sessions[0]?.id;
    if (sessionId) void emit("serial-rx", { sessionId, data });
    return null;
  },
};

/** Dev-only helper hung on `window` for driving the mock from the console. */
export interface BothwireMockApi {
  /** Switch fixture and reload so every hook re-runs its mount effect. */
  use(name: FixtureName): void;
  /** List the available fixtures with their descriptions. */
  list(): void;
  /** Push synthetic RX into a session's terminal / hex / decoder panes. */
  rx(data: string, sessionId?: string): void;
  /** Start a repeating RX ticker; returns a stop function. */
  chatter(lineEveryMs?: number): () => void;
  /**
   * Play a device scenario into the session — the reason the panes can be
   * designed against real data instead of an empty screen (gh #281).
   * Returns a stop function.
   */
  play(name: ScenarioName, sessionId?: string): () => void;
  /** List the available scenarios. */
  scenarios(): void;
  /** Emit any backend event verbatim, for states no fixture covers. */
  emit(event: string, payload: unknown): void;
}

function buildApi(): BothwireMockApi {
  return {
    use(name) {
      if (!(name in FIXTURES)) {
        console.warn(`[bothwire-mock] unknown fixture "${name}"`);
        return;
      }
      loadFixture(name);
      window.location.reload();
    },
    list() {
      for (const [name, f] of Object.entries(FIXTURES)) {
        const mark = name === activeFixture ? "*" : " ";
        console.log(`${mark} ${name.padEnd(9)} ${f.label}`);
      }
    },
    rx(data, sessionId) {
      const id = sessionId ?? currentFixture().sessions[0]?.id;
      if (!id) {
        console.warn("[bothwire-mock] no session in this fixture to receive RX");
        return;
      }
      void emit("serial-rx", { sessionId: id, data });
    },
    chatter(lineEveryMs = 500) {
      let n = 0;
      const timer = window.setInterval(() => {
        this.rx(`[${String(n).padStart(5, "0")}] mock telemetry frame\r\n`);
        n += 1;
      }, lineEveryMs);
      return () => window.clearInterval(timer);
    },
    play(name, sessionId) {
      const text = SCENARIOS[name];
      if (!text) {
        console.warn(`[bothwire-mock] unknown scenario "${name}"`);
        return () => {};
      }
      const id = sessionId ?? currentFixture().sessions[0]?.id;
      if (!id) {
        console.warn("[bothwire-mock] no session in this fixture to play into");
        return () => {};
      }
      const { steps, repeatAt } = parseScenario(text);
      let i = 0;
      let stopped = false;
      let timer: number | undefined;
      const tick = () => {
        if (stopped) return;
        if (i >= steps.length) {
          if (repeatAt === null) return;
          i = repeatAt;
        }
        const step = steps[i++];
        if (step.kind === "delay") {
          timer = window.setTimeout(tick, step.ms);
          return;
        }
        void emit("serial-rx", { sessionId: id, data: step.data });
        // No @rate pacing here: a browser has no baud rate, and the scenario's
        // @delay steps already carry the shape of the traffic.
        timer = window.setTimeout(tick, 0);
      };
      tick();
      console.info(`[bothwire-mock] playing "${name}" (${steps.length} steps) into ${id}`);
      return () => {
        stopped = true;
        if (timer !== undefined) window.clearTimeout(timer);
      };
    },
    scenarios() {
      for (const name of Object.keys(SCENARIOS)) {
        const { steps } = parseScenario(SCENARIOS[name as ScenarioName]);
        console.log(`  ${name.padEnd(12)} ${steps.length} steps`);
      }
    },
    emit(event, payload) {
      void emit(event, payload);
    },
  };
}

/**
 * State a browser test layers over the fixture, set on `window` before the page
 * loads (gh #359): settings overrides, the session list, and fixed answers for
 * commands the fixtures don't cover. `e2e/browser/` uses it to reach screens
 * that need data.
 */
export interface MockSeed {
  settings?: Partial<AppSettings>;
  sessions?: BackendSession[];
  responses?: Record<string, unknown>;
}

/**
 * Install the mock transport. Call before React mounts — the first `invoke`
 * happens in App's mount effect, and a late install would let it throw.
 */
export function installDevMocks(): void {
  loadFixture(initialFixture());
  const seed = (window as unknown as { __BOTHWIRE_MOCK_SEED__?: MockSeed }).__BOTHWIRE_MOCK_SEED__;
  settings = { ...settings, ...seed?.settings };
  if (seed?.sessions) currentFixture().sessions = seed.sessions;

  // `shouldMockEvents` routes `plugin:event|listen` / `|emit` through the mock's
  // own listener registry, which is what makes `emit()` above reach the app's
  // `listen()` handlers. Without it every event-driven pane stays dead.
  mockIPC((cmd, args) => {
    if (seed?.responses && cmd in seed.responses) return seed.responses[cmd];
    const handler = HANDLERS[cmd];
    if (handler) return handler((args ?? {}) as Record<string, unknown>);

    if (!warned.has(cmd)) {
      warned.add(cmd);
      console.warn(
        `[bothwire-mock] no handler for "${cmd}" — returning ` +
          `${isListCommand(cmd) ? "[]" : "null"}. Add one in src/devMocks.ts ` +
          `if this screen needs it.`,
      );
    }
    return isListCommand(cmd) ? [] : null;
  }, { shouldMockEvents: true });

  (window as unknown as { bothwireMock: BothwireMockApi }).bothwireMock = buildApi();

  console.info(
    `[bothwire-mock] browser dev mode — fixture "${activeFixture}". ` +
      `Try bothwireMock.list() / bothwireMock.use("empty") / bothwireMock.chatter().`,
  );
}

/** Exported for tests. */
export const __testing = { FIXTURES, DEFAULT_SETTINGS, isListCommand, HANDLERS, SCENARIOS };
