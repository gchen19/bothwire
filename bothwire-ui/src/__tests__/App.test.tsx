import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, waitFor, within, fireEvent, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import App from "../App";
import { __resetSettingsSync } from "../settingsSync";
import { __setPlatformForTests } from "../platform";
import { TOOLBAR_ACTIONS_MIN_WIDTH, TOOLBAR_LABELS_MIN_WIDTH } from "../layout";

// Shared holder so tests can inspect the last-created mock terminal instance.
const termHolder = vi.hoisted(() => ({ current: null as any }));

// Mock xterm — Terminal constructor needs a DOM element but jsdom doesn't support canvas
vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    options: any = {};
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
    constructor(opts?: any) {
      this.options = opts || {};
      termHolder.current = this;
    }
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => {
  class MockFitAddon {
    fit = vi.fn();
    constructor() {}
  }
  return { FitAddon: MockFitAddon };
});

/** A realistic persisted `AppSettings` payload for `get_settings` mocks. */
const PERSISTED_SETTINGS = {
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
  hex_color_rules: [],
  keybindings: {},
};


/**
 * Controllable `window.matchMedia` (gh #202). jsdom's is inert, so the viewport
 * breakpoint needs a stub whose `matches` we can flip and whose listeners we can
 * fire. Returns a `setNarrow` that drives every live MediaQueryList.
 */
function stubMatchMedia(initialNarrow: boolean) {
  const lists: Array<{
    matches: boolean;
    listeners: Set<(e: { matches: boolean }) => void>;
  }> = [];
  const original = window.matchMedia;

  window.matchMedia = ((query: string) => {
    const entry = { matches: initialNarrow, listeners: new Set<(e: { matches: boolean }) => void>() };
    lists.push(entry);
    return {
      get matches() {
        return entry.matches;
      },
      media: query,
      addEventListener: (_: string, cb: (e: { matches: boolean }) => void) =>
        entry.listeners.add(cb),
      removeEventListener: (_: string, cb: (e: { matches: boolean }) => void) =>
        entry.listeners.delete(cb),
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
      onchange: null,
    } as unknown as MediaQueryList;
  }) as typeof window.matchMedia;

  return {
    setNarrow(narrow: boolean) {
      for (const l of lists) {
        l.matches = narrow;
        for (const cb of l.listeners) cb({ matches: narrow });
      }
    },
    restore() {
      window.matchMedia = original;
    },
  };
}

/**
 * Drive the toolbar's measured width (gh #239).
 *
 * The density ladder is keyed on how wide the *toolbar* is, not the window —
 * the sessions pane between them is resizable, so a window breakpoint is off by
 * up to 240px depending on a setting. That means `matchMedia` can't reach it;
 * the widths arrive through a ResizeObserver, and jsdom measures every element
 * as zero.
 *
 * The stub only ever reports to observers watching `.toolbar`, so the splitter
 * and anything else observing its own box keeps the inert observer from
 * `setup.ts` and is unaffected.
 */
function stubToolbarWidth(initial: number) {
  type Entry = { cb: ResizeObserverCallback; targets: Element[] };
  const entries: Entry[] = [];
  const original = global.ResizeObserver;
  let width = initial;

  const deliver = (entry: Entry) => {
    const toolbars = entry.targets.filter((t) => (t as HTMLElement).classList?.contains("toolbar"));
    if (toolbars.length === 0) return;
    entry.cb(
      toolbars.map((target) => ({ target, contentRect: { width } })) as unknown as ResizeObserverEntry[],
      null as unknown as ResizeObserver,
    );
  };

  global.ResizeObserver = class {
    private entry: Entry;
    constructor(cb: ResizeObserverCallback) {
      this.entry = { cb, targets: [] };
      entries.push(this.entry);
    }
    observe(target: Element) {
      this.entry.targets.push(target);
      deliver(this.entry);
    }
    unobserve() {}
    disconnect() {
      this.entry.targets = [];
    }
  } as unknown as typeof ResizeObserver;

  return {
    setWidth(next: number) {
      width = next;
      for (const entry of entries) deliver(entry);
    },
    restore() {
      global.ResizeObserver = original;
    },
  };
}

describe("App", () => {
  beforeEach(() => {
    // The shortcut assertions below press metaKey, which is only the command
    // modifier on macOS — elsewhere the same actions are on Ctrl (gh #233).
    // Pin the platform so the suite asserts one thing rather than whatever the
    // machine running it happens to be.
    __setPlatformForTests("macos");
    vi.clearAllMocks();
    __resetSettingsSync();
  });

  it("renders without crashing", () => {
    render(<App />);
  });

  it("shows the sidebar with Sessions title", () => {
    render(<App />);
    expect(screen.getByText("Sessions")).toBeInTheDocument();
  });

  // Was "shows the status bar with Disconnected" — which asserted the gh #234
  // bug: with no session at all there is nothing whose connection state that
  // could describe.
  it("shows no status bar until a session exists", () => {
    render(<App />);
    expect(screen.queryByTestId("status-bar")).not.toBeInTheDocument();
    expect(screen.queryByText("Disconnected")).not.toBeInTheDocument();
  });

  it("shows empty session state initially", () => {
    render(<App />);
    expect(screen.getByText("No active sessions")).toBeInTheDocument();
  });

  it("hides toolbar when no sessions are active", () => {
    render(<App />);
    // Toolbar buttons should not be present with no sessions
    expect(screen.queryByText("DTR")).not.toBeInTheDocument();
    expect(screen.queryByText("Clear")).not.toBeInTheDocument();
    expect(screen.queryByTestId("hex-view-toggle")).not.toBeInTheDocument();
  });

  it("decoder pane is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("decoder-pane")).not.toBeInTheDocument();
  });

  afterEach(() => __setPlatformForTests(null));

  // gh #238 — the terminal's DOM node must survive a hex-pane toggle.
  //
  // `term.open(termRef.current)` runs in an effect with `[]` deps, so it fires
  // exactly once. If React ever remounts that div — which it does the moment
  // the element's position in the tree changes, e.g. by wrapping it in a
  // conditionally-rendered splitter — xterm stays bound to a node that is no
  // longer in the document and the terminal goes permanently blank, with no
  // error. This pins the constraint so a layout refactor finds out here.
  it("keeps the terminal's DOM node identity across a panel toggle", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
      return Promise.resolve([] as any);
    });
    const handlerFor = (event: string) =>
      vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
        | ((e: { payload: any }) => void)
        | undefined;

    render(<App />);
    await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());
    act(() =>
      handlerFor("sessions-changed")!({
        payload: [
          {
            id: "s1",
            sessionType: "serial",
            name: "/dev/ttyUSB0",
            port: "/dev/ttyUSB0",
            baud: 115200,
            connected: true,
          },
        ],
      })
    );
    await waitFor(() => expect(screen.getByTestId("hex-view-toggle")).toBeInTheDocument());

    const before = screen.getByTestId("terminal-container");
    fireEvent.click(screen.getByTestId("hex-view-toggle"));
    await waitFor(() => expect(screen.getByTestId("hex-view")).toBeInTheDocument());
    const after = screen.getByTestId("terminal-container");

    expect(after, "the terminal div was recreated — xterm is now orphaned").toBe(before);
  });

  // The other half of gh #233, end to end: on Linux and Windows the user
  // presses Ctrl, and the settings file still holds the macOS-shaped defaults
  // the Rust side has always written. The panel must open anyway.
  it("opens a panel from Ctrl on Linux, from a macOS-shaped settings file", async () => {
    __setPlatformForTests("linux");
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
      return Promise.resolve([] as any);
    });

    render(<App />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));

    // Ctrl+Shift+P, not Cmd+Shift+P — same `toggle_script` action.
    fireEvent.keyDown(window, { key: "P", ctrlKey: true, shiftKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("script-panel-splitter")).toBeInTheDocument()
    );
  });

  // gh #234 — the status bar describes the selected session, so it needs one.
  // The empty home screen used to render a full-width accent band reading
  // "Disconnected / TX: 0 / RX: 0" about a serial port that does not exist.
  describe("status bar (gh #234)", () => {
    const handlerFor = (event: string) =>
      vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
        | ((e: { payload: any }) => void)
        | undefined;

    it("is absent on the empty home screen", async () => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
        return Promise.resolve([] as any);
      });
      render(<App />);
      await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));
      expect(screen.getByText("No active sessions")).toBeInTheDocument();
      expect(screen.queryByTestId("status-bar")).not.toBeInTheDocument();
    });

    it("appears once a serial session exists", async () => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
        return Promise.resolve([] as any);
      });
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());

      act(() =>
        handlerFor("sessions-changed")!({
          payload: [
            {
              id: "s1",
              sessionType: "serial",
              name: "/dev/ttyUSB0",
              port: "/dev/ttyUSB0",
              baud: 115200,
              connected: true,
            },
          ],
        })
      );

      await waitFor(() =>
        expect(screen.getByTestId("status-bar")).toBeInTheDocument()
      );
    });

    it("stays absent for a session another process owns (no gh #186 regression)", async () => {
      // External rows arrive from the discovery sweep, not `sessions-changed`.
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
        // Answer this in its real shape rather than letting it fall through to
        // the blanket `[]`. `[].entries` is `Array.prototype.entries` — a
        // function — and `ExternalSessionPane` polls this command on a timer,
        // so the stray value landed in `setActivity` after the test had
        // finished and crashed the whole run (gh #267).
        if (cmd === "external_session_activity") {
          return Promise.resolve({ entries: [], clients: [] } as any);
        }
        if (cmd === "discover_external_sessions") {
          return Promise.resolve({
            sessions: [
              {
                id: "ext1",
                socket: "/tmp/bothwire-ext1.sock",
                port: "/dev/ttyUSB1",
                connected: true,
                host: "direct",
                pid: 4242,
                bytes_sent: 0,
                bytes_received: 0,
                clients: 0,
                unresponsive: false,
                run_active: false,
              },
            ],
            reaped: [],
          } as any);
        }
        return Promise.resolve([] as any);
      });
      render(<App />);

      await waitFor(() =>
        expect(screen.getByTestId("external-session-pane")).toBeInTheDocument()
      );
      expect(screen.queryByTestId("status-bar")).not.toBeInTheDocument();
    });
  });

  it("script panel is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("script-panel")).not.toBeInTheDocument();
  });

  it("applies persisted terminal appearance (font size/family/scrollback) to xterm on init", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          font_size: 20,
          font_family: "Fira Code",
          scrollback: 4242,
          line_ending: "cr_to_crlf",
          local_echo: false,
          echo_tx_gray: false,
          theme: "dark",
          layout: "sidebar",
          language: "en",
        } as any);
      }
      if (cmd === "list_sessions") {
        return Promise.resolve([
          { id: "s1", sessionType: "serial", port: "/dev/ttyUSB0", baud: 115200, connected: true },
        ] as any);
      }
      return Promise.resolve([] as any);
    });

    render(<App />);

    await waitFor(() => {
      expect(termHolder.current?.options.fontSize).toBe(20);
    });
    expect(termHolder.current.options.scrollback).toBe(4242);
    expect(termHolder.current.options.fontFamily).toContain("Fira Code");
    // Falls back to a monospace chain so a missing font still renders mono.
    expect(termHolder.current.options.fontFamily).toContain("monospace");
  });

  // gh #192 — Cmd+Shift+S and the toolbar List button walk the same three
  // states, and the hidden state must never strand the user with no sessions.
  it("cycles the sessions pane expanded -> rail -> hidden and back", async () => {
    const { fireEvent } = await import("@testing-library/react");
    render(<App />);
    expect(screen.getByTestId("sidebar")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
    expect(await screen.findByTestId("sidebar-rail")).toBeInTheDocument();
    expect(screen.queryByTestId("sidebar")).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
    await waitFor(() =>
      expect(screen.queryByTestId("sidebar-rail")).not.toBeInTheDocument()
    );

    // Hidden with zero sessions open: the toolbar toggle is the visible way back.
    const toggle = screen.getByTestId("sidebar-toggle");
    fireEvent.click(toggle);
    expect(await screen.findByTestId("sidebar")).toBeInTheDocument();
  });

  it("persists the sessions-pane mode when it changes", async () => {
    const { fireEvent } = await import("@testing-library/react");
    render(<App />);
    // Wait for the persisted settings to seed before touching the pane: the
    // write-back is gated on the seed (gh #193), and a cycle landing first
    // would be overwritten by it anyway.
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));
    await waitFor(() => expect(screen.getByTestId("sidebar")).toBeInTheDocument());

    fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "update_settings",
        expect.objectContaining({
          newSettings: expect.objectContaining({ sidebar_mode: "rail" }),
        })
      );
    });
  });

  it("restores persisted panel visibility on startup (gh #193)", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          ...PERSISTED_SETTINGS,
          show_script: true,
          sidebar_mode: "hidden",
        } as any);
      }
      return Promise.resolve([] as any);
    });

    render(<App />);

    // The script panel spans the bottom regardless of session type, so it is
    // the panel observable with no active session.
    await waitFor(() =>
      expect(screen.getByTestId("script-panel-splitter")).toBeInTheDocument()
    );
    // The sessions pane was hidden when the app was last closed (gh #192).
    expect(screen.queryByText("Sessions")).not.toBeInTheDocument();
  });

  it("Reset to Defaults restores default panel visibility (gh #193)", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({ ...PERSISTED_SETTINGS, show_script: true } as any);
      }
      if (cmd === "reset_settings") {
        return Promise.resolve({ ...PERSISTED_SETTINGS, show_script: false } as any);
      }
      return Promise.resolve([] as any);
    });

    render(<App />);
    await waitFor(() =>
      expect(screen.getByTestId("script-panel-splitter")).toBeInTheDocument()
    );

    // Open Settings via its keybinding — the toolbar is hidden with no session.
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("settings-reset")).toBeInTheDocument()
    );
    fireEvent.click(screen.getByTestId("settings-reset"));

    await waitFor(() =>
      expect(screen.queryByTestId("script-panel-splitter")).not.toBeInTheDocument()
    );
  });

  it("persists a panel toggled from a keybinding (gh #193)", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
      return Promise.resolve([] as any);
    });

    render(<App />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));

    // Cmd+Shift+P — the default `toggle_script` binding.
    fireEvent.keyDown(window, { key: "P", metaKey: true, shiftKey: true });
    await waitFor(() =>
      expect(screen.getByTestId("script-panel-splitter")).toBeInTheDocument()
    );

    await waitFor(() => {
      const write = vi
        .mocked(invoke)
        .mock.calls.filter((c) => c[0] === "update_settings")
        .pop();
      expect(write).toBeDefined();
      expect((write![1] as any).newSettings.show_script).toBe(true);
    });
  });

  it("mounts TransferProgress (listens for transfer-progress events)", () => {
    render(<App />);
    // TransferProgress registers a `transfer-progress` listener on mount; its
    // presence proves the overlay is wired into the app tree (gh #117).
    const listened = vi
      .mocked(listen)
      .mock.calls.map((c) => c[0]);
    expect(listened).toContain("transfer-progress");
  });

  it("does not render the transfer overlay until a transfer-progress event arrives", () => {
    render(<App />);
    // The overlay stays hidden with no active transfer.
    expect(screen.queryByTestId("transfer-progress")).not.toBeInTheDocument();
    // The transfer dialog is also closed by default.
    expect(screen.queryByTestId("transfer-dialog")).not.toBeInTheDocument();
  });

  // ── Modbus connections are first-class sessions (gh #191) ───────────────

  const MODBUS_RTU_SESSION = {
    id: "mb-1",
    name: "PLC #7",
    config: {
      transportType: "serialRtu",
      serialPort: "/dev/cu.usbserial-X",
      serialConfig: {
        baud_rate: 19200,
        data_bits: 8,
        stop_bits: 1,
        parity: "none",
        flow_control: "none",
      },
      tcpHost: "",
      tcpPort: 502,
      unitId: 7,
      timeoutMs: 1000,
      retries: 0,
    },
    connected: true,
    polling: false,
  };

  /** invoke mock that reports one live Modbus RTU client session. */
  function mockModbusBackend(
    calls?: Array<{ cmd: string; args?: Record<string, unknown> }>,
  ) {
    vi.mocked(invoke).mockImplementation((cmd: string, args?: any) => {
      calls?.push({ cmd, args });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([MODBUS_RTU_SESSION] as any);
        case "get_settings":
          return Promise.resolve({ layout: "sidebar", theme: "dark" } as any);
        default:
          return Promise.resolve([] as any);
      }
    });
  }

  it("lists a live Modbus connection in the sidebar with transport + endpoint", async () => {
    mockModbusBackend();
    render(<App />);

    expect(await screen.findByText("PLC #7")).toBeInTheDocument();
    expect(
      screen.getByText("RTU /dev/cu.usbserial-X @ 19200")
    ).toBeInTheDocument();
    expect(screen.queryByText("No active sessions")).not.toBeInTheDocument();
  });

  it("selecting the Modbus session shows the panel and hides serial chrome", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    mockModbusBackend();
    render(<App />);

    await user.click(await screen.findByText("PLC #7"));

    // The Modbus panel owns the content area…
    expect(await screen.findByTestId("modbus-panel")).toBeInTheDocument();
    // …and the serial-only toolbar controls + status bar are gone (they'd
    // otherwise act on / report a session the user can't see.)
    expect(screen.queryByText("DTR")).not.toBeInTheDocument();
    expect(screen.queryByText("RTS")).not.toBeInTheDocument();
    expect(screen.queryByTestId("hex-view-toggle")).not.toBeInTheDocument();
    expect(screen.queryByTestId("tx-counter")).not.toBeInTheDocument();
    expect(screen.queryByText("Disconnected")).not.toBeInTheDocument();
  });

  it("closing the sidebar entry disconnects the Modbus session", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    mockModbusBackend(calls);
    render(<App />);

    await screen.findByText("PLC #7");
    const entry = screen.getByTestId("sidebar-session-mb-1");
    await user.click(within(entry).getByTitle("Close session"));

    await waitFor(() => {
      const call = calls.find((c) => c.cmd === "modbus_disconnect");
      expect(call).toBeDefined();
      expect((call!.args as { sessionId: string }).sessionId).toBe("mb-1");
    });
  });

  it("lists a running Modbus server/simulator as a session", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "modbus_server_status") {
        return Promise.resolve([
          {
            id: "srv-1",
            name: "Simulator",
            bindAddress: "127.0.0.1:5020",
            connectionCount: 0,
            requestCount: 0,
            running: true,
          },
        ] as any);
      }
      if (cmd === "get_settings") return Promise.resolve({} as any);
      return Promise.resolve([] as any);
    });
    render(<App />);

    expect(await screen.findByText("Simulator")).toBeInTheDocument();
    expect(screen.getByText("TCP Server 127.0.0.1:5020")).toBeInTheDocument();
  });

  it("recovers the selection when the Modbus session disappears from the backend", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    let live: any[] = [MODBUS_RTU_SESSION];
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "modbus_sessions_list") return Promise.resolve(live as any);
      if (cmd === "get_settings") return Promise.resolve({} as any);
      return Promise.resolve([] as any);
    });
    render(<App />);

    await user.click(await screen.findByText("PLC #7"));
    await screen.findByTestId("modbus-panel");

    // Backend drops the session (disconnected from the panel / CLI / MCP).
    live = [];
    await waitFor(
      () => expect(screen.getByText("No active sessions")).toBeInTheDocument(),
      { timeout: 4000 },
    );
    expect(screen.queryByTestId("modbus-panel")).not.toBeInTheDocument();
  });

  it("does not call select_session for a Modbus entry (it lives in its own registry)", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    mockModbusBackend(calls);
    render(<App />);

    await user.click(await screen.findByText("PLC #7"));
    await screen.findByTestId("modbus-panel");
    expect(calls.find((c) => c.cmd === "select_session")).toBeUndefined();
  });

  // gh #178 — the UI used to know only about sessions it created itself, so a
  // CLI/MCP session was invisible and a reload emptied the sidebar.
  describe("session list reconciliation", () => {
    /** Capture the handler App registered for a given Tauri event. */
    const handlerFor = (event: string) => {
      const call = vi
        .mocked(listen)
        .mock.calls.find((c) => c[0] === event);
      return call?.[1] as ((e: { payload: any }) => void) | undefined;
    };

    it("hydrates the session list from the backend on mount", async () => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "list_sessions") {
          return Promise.resolve([
            {
              id: "cli-session",
              sessionType: "serial",
              name: "/dev/ttyUSB9",
              port: "/dev/ttyUSB9",
              baud: 9600,
              connected: true,
            },
          ]);
        }
        return Promise.resolve([]);
      });

      render(<App />);

      // A session this window never created still shows up in the sidebar.
      await waitFor(() => {
        expect(screen.getByText("/dev/ttyUSB9")).toBeInTheDocument();
      });
      expect(screen.getByText("9600 baud")).toBeInTheDocument();
    });

    it("subscribes to sessions-changed", () => {
      render(<App />);
      const listened = vi.mocked(listen).mock.calls.map((c) => c[0]);
      expect(listened).toContain("sessions-changed");
    });

    it("adopts a session announced by a sessions-changed event", async () => {
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());

      handlerFor("sessions-changed")!({
        payload: [
          {
            id: "agent-session",
            sessionType: "serial",
            name: "/dev/ttyACM3",
            port: "/dev/ttyACM3",
            baud: 57600,
            connected: true,
          },
        ],
      });

      await waitFor(() => {
        expect(screen.getByText("/dev/ttyACM3")).toBeInTheDocument();
      });
    });

    it("removes a session the backend no longer lists", async () => {
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());
      const emit = handlerFor("sessions-changed")!;

      emit({
        payload: [
          { id: "s1", sessionType: "serial", port: "/dev/ttyUSB1", baud: 115200, connected: true },
        ],
      });
      await waitFor(() => {
        expect(screen.getByText("/dev/ttyUSB1")).toBeInTheDocument();
      });

      emit({ payload: [] });
      await waitFor(() => {
        expect(screen.queryByText("/dev/ttyUSB1")).not.toBeInTheDocument();
      });
      expect(screen.getByText("No active sessions")).toBeInTheDocument();
    });

    it("upserts a session-status tick for a session it has never seen", async () => {
      render(<App />);
      await waitFor(() => expect(handlerFor("session-status")).toBeDefined());

      // Previously this was a `prev.map(...)`, which silently discarded the
      // tick — the exact reason CLI sessions stayed invisible.
      handlerFor("session-status")!({
        payload: {
          sessionId: "unknown-session",
          connected: true,
          port: "/dev/ttyUSB4",
          baud: 115200,
        },
      });

      await waitFor(() => {
        expect(screen.getByText("/dev/ttyUSB4")).toBeInTheDocument();
      });
    });

    // gh #302 — a board that resets can come back as another port.
    it("follows the selected session's port name in the status bar", async () => {
      vi.mocked(invoke).mockImplementation((cmd: string) =>
        Promise.resolve(
          (cmd === "list_sessions"
            ? [{ id: "s1", sessionType: "serial", port: "/dev/ttyACM1", baud: 115200, connected: true }]
            : []) as any
        )
      );
      render(<App />);
      const bar = await screen.findByTestId("status-bar");
      await waitFor(() => expect(bar).toHaveTextContent("/dev/ttyACM1 @ 115200"));

      const status = vi.mocked(listen).mock.calls.filter((c) => c[0] === "session-status");
      act(() => {
        for (const [, handler] of status) {
          handler({ payload: { sessionId: "s1", connected: true, port: "/dev/ttyACM2" } } as any);
        }
      });
      expect(bar).toHaveTextContent("/dev/ttyACM2 @ 115200");
    });

    it("subscribes to session-clients-changed", () => {
      render(<App />);
      const listened = vi.mocked(listen).mock.calls.map((c) => c[0]);
      expect(listened).toContain("session-clients-changed");
    });

    it("subscribes to settings-changed so sibling windows stay in sync", () => {
      render(<App />);
      const listened = vi.mocked(listen).mock.calls.map((c) => c[0]);
      expect(listened).toContain("settings-changed");
    });

    // gh #384: settings were reset without a word.
    it("says which config files were damaged, and where the copies are", async () => {
      const mock = (problems: unknown) =>
        vi.mocked(invoke).mockImplementation((cmd: string) =>
          Promise.resolve(
            (cmd === "get_config_problems"
              ? problems
              : cmd === "get_settings"
                ? { ...PERSISTED_SETTINGS }
                : []) as any
          )
        );
      const none = { unreadable: null, lost: [], copy: null, copyError: null };
      mock([
        { ...none, file: "/c/settings.json", lost: ["font_size", "layout"], copy: "/c/copy-1" },
        { ...none, file: "/c/macros.json", unreadable: "EOF", copyError: "disk full" },
      ]);
      render(<App />);
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent(
        /\/c\/settings\.json .*font_size, layout\..*kept in \/c\/copy-1/
      );
      expect(alert).toHaveTextContent(/\/c\/macros\.json .*\(EOF\).*disk full/);

      fireEvent.click(within(alert).getAllByRole("button", { name: "Dismiss" })[0]);
      expect(alert).not.toHaveTextContent("settings.json");
      expect(alert).toHaveTextContent("macros.json");
      fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });

    describe("settings writes (gh #356)", () => {
      const settingsChanged = (payload: object) =>
        act(() =>
          (vi.mocked(listen).mock.calls.filter((c) => c[0] === "settings-changed").at(-1)![1] as (
            e: unknown
          ) => void)({ payload })
        );
      const writes = () =>
        vi
          .mocked(invoke)
          .mock.calls.filter((c) => c[0] === "update_settings")
          .map((c) => c[1] as { newSettings: Record<string, unknown>; origin: string });

      const start = async (save: () => Promise<unknown>) => {
        vi.mocked(invoke).mockImplementation((cmd: string) => {
          if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
          if (cmd === "update_settings") return save() as any;
          return Promise.resolve([] as any);
        });
        render(<App />);
        await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_settings"));
        await act(async () => {});
        fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
        await waitFor(() => expect(writes()).toHaveLength(1));
      };

      it("shows a failed save until it is dismissed", async () => {
        await start(() => Promise.reject("disk full"));
        expect(await screen.findByRole("alert")).toHaveTextContent(/disk full/);
        fireEvent.click(screen.getByTestId("alert-banner-dismiss"));
        expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      });

      it("does not undo a newer change when its own save comes back", async () => {
        await start(() => Promise.resolve(null));
        const saved = writes()[0];
        expect(saved.newSettings.sidebar_mode).toBe("rail");

        // Hide the pane, then hear about the save that made it a rail.
        fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
        settingsChanged({ ...saved.newSettings, origin: saved.origin });
        await waitFor(() => expect(writes()).toHaveLength(2));
        expect(writes()[1].newSettings.sidebar_mode).toBe("hidden");
        expect(screen.queryByTestId("sidebar-rail")).not.toBeInTheDocument();
      });

      it("takes another window's change, and keeps it in the next save", async () => {
        await start(() => Promise.resolve(null));
        settingsChanged({
          ...writes()[0].newSettings,
          batch_folder_path: "/scripts",
          sidebar_mode: "expanded",
          origin: null,
        });
        expect(await screen.findByTestId("sidebar")).toBeInTheDocument();
        fireEvent.keyDown(window, { key: "s", metaKey: true, shiftKey: true });
        await waitFor(() => expect(writes()).toHaveLength(2));
        expect(writes()[1].newSettings.batch_folder_path).toBe("/scripts");
        expect(writes()[1].newSettings).not.toHaveProperty("origin");
      });
    });
  });

  // gh #182 — port of the Swift app's "a script is attached" border. The user
  // must be able to tell that something else is driving the port they're typing
  // into.
  describe("agent/CLI driven indicator", () => {
    const handlerFor = (event: string) => {
      const call = vi.mocked(listen).mock.calls.find((c) => c[0] === event);
      return call?.[1] as ((e: { payload: any }) => void) | undefined;
    };

    beforeEach(() => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "list_sessions") {
          return Promise.resolve([
            {
              id: "s1",
              sessionType: "serial",
              port: "/dev/ttyUSB0",
              baud: 115200,
              connected: true,
              clientCount: 0,
            },
          ]);
        }
        return Promise.resolve([]);
      });
    });

    it("marks the session and terminal when a client attaches", async () => {
      render(<App />);
      await waitFor(() => expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument());
      handlerFor("session-clients-changed")!({
        payload: { sessionId: "s1", clientCount: 1 },
      });

      await waitFor(() => {
        expect(screen.getByTestId("session-driven-s1")).toBeInTheDocument();
      });
      expect(screen.getByTestId("terminal-container")).toHaveClass("driven");
    });

    it("keeps the indicator lit briefly after the last client detaches", async () => {
      vi.useFakeTimers();
      try {
        render(<App />);
        // list_sessions resolves on a microtask; flush it under fake timers.
        await vi.advanceTimersByTimeAsync(0);
        handlerFor("session-clients-changed")!({
          payload: { sessionId: "s1", clientCount: 1 },
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(screen.getByTestId("session-driven-s1")).toBeInTheDocument();

        // Detach — a one-shot `bothwire send` would otherwise flicker invisibly.
        handlerFor("session-clients-changed")!({
          payload: { sessionId: "s1", clientCount: 0 },
        });
        await vi.advanceTimersByTimeAsync(1000);
        expect(screen.getByTestId("session-driven-s1")).toBeInTheDocument();

        await vi.advanceTimersByTimeAsync(2500);
        expect(screen.queryByTestId("session-driven-s1")).not.toBeInTheDocument();
      } finally {
        vi.useRealTimers();
      }
    });

    it("stays lit while a second client is still attached", async () => {
      vi.useFakeTimers();
      try {
        render(<App />);
        await vi.advanceTimersByTimeAsync(0);
        const emit = handlerFor("session-clients-changed")!;
        emit({ payload: { sessionId: "s1", clientCount: 2 } });
        await vi.advanceTimersByTimeAsync(0);
        // One of two detaches — the count is still non-zero, so no linger timer.
        emit({ payload: { sessionId: "s1", clientCount: 1 } });
        await vi.advanceTimersByTimeAsync(5000);
        expect(screen.getByTestId("session-driven-s1")).toBeInTheDocument();
      } finally {
        vi.useRealTimers();
      }
    });

    it("hydrates an already-attached client on mount", async () => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "list_sessions") {
          return Promise.resolve([
            {
              id: "s1",
              sessionType: "serial",
              port: "/dev/ttyUSB0",
              baud: 115200,
              connected: true,
              clientCount: 1,
            },
          ]);
        }
        return Promise.resolve([]);
      });
      render(<App />);
      // A window opened while an agent was already driving must show it, not
      // wait for the next attach/detach transition.
      await waitFor(() => {
        expect(screen.getByTestId("session-driven-s1")).toBeInTheDocument();
      });
    });

    it("ignores an event with no session id", async () => {
      render(<App />);
      await waitFor(() => expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument());
      handlerFor("session-clients-changed")!({ payload: {} });
      expect(screen.queryByTestId("session-driven-s1")).not.toBeInTheDocument();
    });
  });

  // gh #183 — the toolbar toggle only exists once a serial session is
  // selected. Driving a full connect flow here would test the dialog, not the
  // toggle, so this covers the absence case; the retry logic itself is tested
  // in Rust and the indicator in StatusBar.test.tsx.
  describe("auto-reconnect toggle", () => {
    it("is not offered until a serial session is selected", async () => {
      render(<App />);
      await waitFor(() => {
        expect(screen.queryByTestId("auto-reconnect-toggle")).not.toBeInTheDocument();
      });
    });
  });

  // ── Responsive chrome (gh #202 / #203) ─────────────────────────────────────

  describe("narrow-window sessions pane (gh #202)", () => {
    let mm: ReturnType<typeof stubMatchMedia>;
    afterEach(() => mm?.restore());

    const settingsMock = (extra: Record<string, unknown> = {}) => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") {
          return Promise.resolve({ ...PERSISTED_SETTINGS, ...extra } as any);
        }
        return Promise.resolve([] as any);
      });
    };

    it("renders the rail on a narrow window while the preference stays expanded", async () => {
      mm = stubMatchMedia(true);
      settingsMock();
      render(<App />);

      await waitFor(() =>
        expect(screen.getByTestId("sidebar-rail")).toBeInTheDocument()
      );
      // The full list is not rendered...
      expect(screen.queryByTestId("sidebar")).not.toBeInTheDocument();

      // ...but nothing was written back: the stored mode is still "expanded",
      // so a wide display next launch still gets the full list.
      const writes = vi
        .mocked(invoke)
        .mock.calls.filter((c) => c[0] === "update_settings");
      expect(writes).toHaveLength(0);
    });

    it("restores the expanded pane when the window widens again", async () => {
      mm = stubMatchMedia(true);
      settingsMock();
      render(<App />);
      await waitFor(() =>
        expect(screen.getByTestId("sidebar-rail")).toBeInTheDocument()
      );

      act(() => mm.setNarrow(false));

      await waitFor(() =>
        expect(screen.getByTestId("sidebar")).toBeInTheDocument()
      );
      expect(screen.queryByTestId("sidebar-rail")).not.toBeInTheDocument();
      // Still no persistence triggered by resizing alone.
      expect(
        vi.mocked(invoke).mock.calls.filter((c) => c[0] === "update_settings")
      ).toHaveLength(0);
    });

    it("leaves a hidden pane hidden — width never overrides an explicit choice", async () => {
      mm = stubMatchMedia(true);
      settingsMock({ sidebar_mode: "hidden" });
      render(<App />);

      await waitFor(() =>
        expect(screen.getByTestId("sidebar-toggle")).toBeInTheDocument()
      );
      expect(screen.queryByTestId("sidebar-rail")).not.toBeInTheDocument();
      expect(screen.queryByTestId("sidebar")).not.toBeInTheDocument();
    });
  });

  describe("tab strip visibility (gh #203)", () => {
    const tabsSettings = () => {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") {
          return Promise.resolve({
            ...PERSISTED_SETTINGS,
            layout: "tabs",
          } as any);
        }
        if (cmd === "list_sessions") return Promise.resolve([] as any);
        return Promise.resolve([] as any);
      });
    };

    const handlerFor = (event: string) =>
      vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
        | ((e: { payload: any }) => void)
        | undefined;

    const session = (id: string, port: string) => ({
      id,
      sessionType: "serial",
      name: port,
      port,
      baud: 115200,
      connected: true,
    });

    it("hides the strip with a single session and keeps New Connection reachable", async () => {
      tabsSettings();
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());

      act(() =>
        handlerFor("sessions-changed")!({ payload: [session("s1", "/dev/ttyUSB0")] })
      );

      await waitFor(() =>
        expect(screen.getByTestId("toolbar-new-connection")).toBeInTheDocument()
      );
      // One tab is not worth a row of chrome — but the way to open a second
      // session must survive, which is what the toolbar button above is for.
      expect(screen.queryByTestId("tab-new-connection")).not.toBeInTheDocument();
    });

    it("brings the strip back once a second session exists", async () => {
      tabsSettings();
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());

      act(() =>
        handlerFor("sessions-changed")!({
          payload: [session("s1", "/dev/ttyUSB0"), session("s2", "/dev/ttyUSB1")],
        })
      );

      await waitFor(() =>
        expect(screen.getByTestId("tab-new-connection")).toBeInTheDocument()
      );
    });

    it("offers New Connection on the welcome screen with no sessions", async () => {
      tabsSettings();
      render(<App />);
      await waitFor(() =>
        expect(screen.getByText("New Connection")).toBeInTheDocument()
      );
    });
  });

  // ── Toolbar controls by session type (gh #236) ───────────────────────────────
  //
  // The toolbar gates by session *type*, and #236 asks which of those gates are
  // capability-shaped and which are accidents. These assert both directions:
  // widening a gate too far fails as loudly as leaving one too narrow, so the
  // next session type added can't quietly inherit the wrong set.

  describe("toolbar controls by session type (gh #236)", () => {
    /** Works the same for a shell as for a UART, and sits in the toolbar row. */
    const TERMINAL_GENERIC = ["toolbar-clear", "log-toggle", "macro-toggle"];
    /**
     * Terminal-generic too, but tier 3 — reachable only once the overflow is
     * open (gh #239). Listed separately so "moved into the overflow" and
     * "silently dropped" cannot look the same to this suite.
     */
    const TERMINAL_GENERIC_OVERFLOW = [
      "log-format-select",
      "font-size-decrease",
      "font-size-increase",
    ];
    /** Needs a real serial port behind it. */
    const SERIAL_ONLY = [
      "auto-reconnect-toggle",
      "echo-toggle",
      "send-file-btn",
      "transfer-btn",
      "hex-view-toggle",
      "decoder-toggle",
      "script-toggle",
    ];
    /** Serial-only, and in the overflow. */
    const SERIAL_ONLY_OVERFLOW = ["line-ending-select"];

    const handlerFor = (event: string) =>
      vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
        | ((e: { payload: any }) => void)
        | undefined;

    async function renderWithSession(sessionType: string) {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
        return Promise.resolve([] as any);
      });
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());
      act(() =>
        handlerFor("sessions-changed")!({
          payload: [
            {
              id: "s1",
              sessionType,
              name: sessionType === "serial" ? "/dev/ttyUSB0" : "localhost",
              port: sessionType === "serial" ? "/dev/ttyUSB0" : undefined,
              baud: sessionType === "serial" ? 115200 : undefined,
              connected: true,
            },
          ],
        })
      );
      await waitFor(() => expect(screen.getByTestId("modbus-toggle")).toBeInTheDocument());
    }

    /** Which of `ids` the toolbar is currently rendering. */
    const present = (ids: string[]) => ids.filter((id) => screen.queryByTestId(id) !== null);

    /** Open the `⋯` menu so its contents are in the tree. */
    const openOverflow = async () => {
      fireEvent.click(screen.getByTestId("toolbar-overflow"));
      await waitFor(() =>
        expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument()
      );
    };

    it("a serial session gets every control", async () => {
      await renderWithSession("serial");
      const row = [...TERMINAL_GENERIC, ...SERIAL_ONLY];
      expect(present(row)).toEqual(row);
      await openOverflow();
      const menu = [...TERMINAL_GENERIC_OVERFLOW, ...SERIAL_ONLY_OVERFLOW];
      expect(present(menu)).toEqual(menu);
    });

    it.each(["ssh", "shell"])(
      "a %s session gets every terminal-generic control",
      async (type) => {
        await renderWithSession(type);
        expect(present(TERMINAL_GENERIC)).toEqual(TERMINAL_GENERIC);
        await openOverflow();
        expect(present(TERMINAL_GENERIC_OVERFLOW)).toEqual(TERMINAL_GENERIC_OVERFLOW);
      }
    );

    it.each(["ssh", "shell"])("a %s session gets no serial-only control", async (type) => {
      await renderWithSession(type);
      expect(present(SERIAL_ONLY)).toEqual([]);
      await openOverflow();
      expect(present(SERIAL_ONLY_OVERFLOW)).toEqual([]);
    });
  });

  // ── Toolbar tiers (gh #239) ────────────────────────────────────────────────
  //
  // 21 controls of identical weight wrapped to a second row at 1400px. Three
  // things had to become true and none of them are visible in a screenshot: a
  // toggle has to *say* it is pressed, the row has to shed rather than wrap, and
  // what it sheds has to still be reachable. Each is asserted below.

  describe("toolbar tiers (gh #239)", () => {
    const handlerFor = (event: string) =>
      vi.mocked(listen).mock.calls.find((c) => c[0] === event)?.[1] as
        | ((e: { payload: any }) => void)
        | undefined;

    async function renderSerial() {
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings") return Promise.resolve({ ...PERSISTED_SETTINGS } as any);
        return Promise.resolve([] as any);
      });
      render(<App />);
      await waitFor(() => expect(handlerFor("sessions-changed")).toBeDefined());
      act(() =>
        handlerFor("sessions-changed")!({
          payload: [
            {
              id: "s1",
              sessionType: "serial",
              name: "/dev/ttyUSB0",
              port: "/dev/ttyUSB0",
              baud: 115200,
              connected: true,
            },
          ],
        })
      );
      await waitFor(() => expect(screen.getByTestId("modbus-toggle")).toBeInTheDocument());
    }

    it("states what a toggle's state is, not just its colour", async () => {
      await renderSerial();
      // Before this, "on" and "off" differed only by an accent border — nothing
      // a screen reader could read and nothing a colour-blind user could see.
      const hex = screen.getByTestId("hex-view-toggle");
      expect(hex).toHaveAttribute("aria-pressed", "false");
      fireEvent.click(hex);
      await waitFor(() =>
        expect(screen.getByTestId("hex-view-toggle")).toHaveAttribute("aria-pressed", "true")
      );
    });

    it("gives every toggle an accessible name, label shown or not", async () => {
      await renderSerial();
      for (const id of [
        "hex-view-toggle",
        "decoder-toggle",
        "activity-toggle",
        "script-toggle",
        "echo-toggle",
        "auto-reconnect-toggle",
      ]) {
        expect(screen.getByTestId(id).getAttribute("aria-label")).toBeTruthy();
      }
    });

    it("sorts controls into groups rather than 21 equal pills", async () => {
      await renderSerial();
      // The tiers exist as containers, which is what lets the row shed by tier
      // instead of wrapping. A flat toolbar has nothing to shed.
      expect(screen.getByTestId("toolbar-actions")).toBeInTheDocument();
      expect(screen.getByTestId("toolbar-device-toggles")).toBeInTheDocument();
      expect(screen.getByTestId("toolbar-view-toggles")).toBeInTheDocument();
    });

    describe("density ladder", () => {
      let toolbar: ReturnType<typeof stubToolbarWidth>;
      afterEach(() => toolbar?.restore());

      const ROOMY = TOOLBAR_LABELS_MIN_WIDTH + 100;

      /** Is the control in the toolbar row (as opposed to the overflow panel)? */
      const inRow = (id: string) =>
        screen.queryByTestId(id)?.closest(".toolbar-overflow-panel") == null &&
        screen.queryByTestId(id) !== null;

      it("keeps labels and both file actions in the row when there is room", async () => {
        toolbar = stubToolbarWidth(ROOMY);
        await renderSerial();
        expect(screen.getByTestId("hex-view-toggle")).toHaveTextContent("Hex");
        expect(inRow("send-file-btn")).toBe(true);
        expect(inRow("transfer-btn")).toBe(true);
      });

      it("drops toggle labels below TOOLBAR_LABELS_MIN_WIDTH, keeping the icon", async () => {
        toolbar = stubToolbarWidth(ROOMY);
        await renderSerial();
        act(() => toolbar.setWidth(TOOLBAR_LABELS_MIN_WIDTH - 1));
        await waitFor(() =>
          expect(screen.getByTestId("hex-view-toggle")).not.toHaveTextContent("Hex")
        );
        // The name survives the label — a visual economy, not a capability the
        // assistive tree loses.
        expect(screen.getByTestId("hex-view-toggle").getAttribute("aria-label")).toBeTruthy();
        // The next rung down has not been taken yet.
        expect(inRow("send-file-btn")).toBe(true);
      });

      it("moves the file actions into the overflow below TOOLBAR_ACTIONS_MIN_WIDTH", async () => {
        toolbar = stubToolbarWidth(ROOMY);
        await renderSerial();
        act(() => toolbar.setWidth(TOOLBAR_ACTIONS_MIN_WIDTH - 1));

        await waitFor(() => expect(screen.queryByTestId("send-file-btn")).toBeNull());
        expect(screen.queryByTestId("transfer-btn")).toBeNull();

        // Moved, not dropped: the whole justification for shedding.
        fireEvent.click(screen.getByTestId("toolbar-overflow"));
        await waitFor(() =>
          expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument()
        );
        expect(inRow("send-file-btn")).toBe(false);
        expect(screen.getByTestId("send-file-btn")).toBeInTheDocument();
        expect(screen.getByTestId("transfer-btn")).toBeInTheDocument();
      });

      it("restores them when the toolbar gets its room back", async () => {
        toolbar = stubToolbarWidth(TOOLBAR_ACTIONS_MIN_WIDTH - 1);
        await renderSerial();
        expect(screen.queryByTestId("send-file-btn")).toBeNull();
        act(() => toolbar.setWidth(ROOMY));
        await waitFor(() => expect(inRow("send-file-btn")).toBe(true));
      });

      it("sheds nothing while the width is still unknown", async () => {
        // jsdom measures zero, and so does a real window before first paint. A
        // hook that read that as "extremely narrow" would flash a condensed
        // toolbar on every launch.
        toolbar = stubToolbarWidth(0);
        await renderSerial();
        expect(screen.getByTestId("hex-view-toggle")).toHaveTextContent("Hex");
        expect(inRow("send-file-btn")).toBe(true);
      });
    });
  });

  // ── Home launcher (gh #240) ────────────────────────────────────────────────
  //
  // The launcher's own behaviour is covered in HomeLauncher.test.tsx. What only
  // App can show is the round trip: a connection opened from the home screen
  // reaches the same `connect` the dialog uses, and is written back so it is
  // still there next launch.

  describe("home launcher round trip (gh #240)", () => {
    const homeMock = (recents: unknown[] = []) =>
      vi.mocked(invoke).mockImplementation((cmd: string) => {
        if (cmd === "get_settings")
          return Promise.resolve({
            ...PERSISTED_SETTINGS,
            recent_connections: recents,
          } as any);
        if (cmd === "list_ports")
          return Promise.resolve([
            { path: "/dev/ttyUSB0", description: "Quad RS232-HS" },
          ] as any);
        if (cmd === "connect") return Promise.resolve("session-1" as any);
        return Promise.resolve([] as any);
      });

    const settingsWrites = () =>
      vi
        .mocked(invoke)
        .mock.calls.filter((c) => c[0] === "update_settings")
        .map((c) => (c[1] as any).newSettings);

    it("shows the launcher instead of a one-button void when there are no sessions", async () => {
      homeMock();
      render(<App />);
      await waitFor(() => expect(screen.getByTestId("home-launcher")).toBeInTheDocument());
      await waitFor(() => expect(screen.getByTestId("home-ports")).toBeInTheDocument());
    });

    it("connects a detected port and remembers it for next launch", async () => {
      homeMock();
      render(<App />);
      await waitFor(() => expect(screen.getByTestId("home-port-0")).toBeInTheDocument());

      fireEvent.click(screen.getByTestId("home-port-0"));

      // The same command the dialog's Connect issues — a second connect path is
      // how the two drift.
      await waitFor(() =>
        expect(vi.mocked(invoke).mock.calls.some((c) => c[0] === "connect")).toBe(true)
      );

      await waitFor(() => {
        const last = settingsWrites().at(-1);
        expect(last?.recent_connections?.[0]).toMatchObject({
          kind: "serial",
          port: "/dev/ttyUSB0",
        });
      });
    });

    it("offers a stored recent at the top, ready to reopen", async () => {
      homeMock([
        {
          kind: "serial",
          label: "/dev/ttyUSB0",
          port: "/dev/ttyUSB0",
          baud_rate: 9600,
          data_bits: 8,
          stop_bits: 1,
          parity: "none",
          flow_control: "none",
          last_used: new Date().toISOString(),
        },
      ]);
      render(<App />);
      await waitFor(() => expect(screen.getByTestId("home-recent-0")).toBeInTheDocument());
      expect(screen.getByTestId("home-recent-0").textContent).toContain("9600 8N1");
    });

    it("does not write anything just for rendering the launcher", async () => {
      // Reading history is not a reason to rewrite the settings file.
      homeMock();
      render(<App />);
      await waitFor(() => expect(screen.getByTestId("home-launcher")).toBeInTheDocument());
      expect(settingsWrites()).toHaveLength(0);
    });
  });
});
