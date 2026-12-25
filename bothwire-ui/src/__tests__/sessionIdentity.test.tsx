// Two devices, one window (gh #357, #358).
//
// The rule under test: what the window shows is what its controls drive, and
// each session's terminal, counters and log state are its own. The backend
// here is a stand-in that, like the real one was, keeps its own idea of an
// active session and moves it when another client opens, selects or closes one.
// Every byte is recorded against the device that got it, so a command sent
// without an id lands wherever that pointer happens to be.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent, act, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import App from "../App";
import { __resetSettingsSync } from "../settingsSync";

const xterm = vi.hoisted(() => ({ all: [] as any[] }));

vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options: any;
    cols = 80;
    rows = 24;
    text = "";
    host: HTMLElement | null = null;
    disposed = false;
    type: (data: string) => void = () => {};
    constructor(options: any) {
      this.options = { ...options };
      xterm.all.push(this);
    }
    open(el: HTMLElement) {
      this.host = el;
      const input = document.createElement("textarea");
      input.className = "xterm-helper-textarea";
      el.appendChild(input);
    }
    loadAddon() {}
    onData(cb: (data: string) => void) {
      this.type = cb;
    }
    onTitleChange() {}
    osc: Record<number, (data: string) => boolean> = {};
    parser = {
      registerOscHandler: (id: number, cb: (data: string) => boolean) => void (this.osc[id] = cb),
    };
    onResize() {}
    write(data: string) {
      this.text += data;
    }
    writeln(data: string) {
      this.text += `${data}\n`;
    }
    clear() {
      this.text = "";
    }
    reset() {
      this.text = "";
    }
    focus() {
      this.host?.querySelector("textarea")?.focus();
    }
    dispose() {
      this.disposed = true;
      this.host?.querySelector("textarea")?.remove();
    }
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));

const SETTINGS = {
  font_size: 14,
  font_family: "JetBrains Mono",
  line_ending: "cr_to_crlf",
  local_echo: false,
  echo_tx_gray: false,
  scrollback: 10000,
  theme: "dark",
  mode: "dark",
  language: "en",
  sidebar_mode: "expanded",
  layout: "sidebar",
  keybindings: {},
};

interface Row {
  id: string;
  sessionType: string;
  port: string;
  baud: number;
  connected: boolean;
}

const row = (id: string): Row => ({
  id,
  sessionType: "serial",
  port: `/dev/tty-${id}`,
  baud: 115200,
  connected: true,
});

/** The registry behind the app, driven by the window and by other clients. */
class Backend {
  rows: Row[] = [];
  active: string | null = null;
  /** `"<device> <command>"` for everything that reached a device. */
  reached: string[] = [];
  logging = new Set<string>();

  emit(event: string, payload: unknown) {
    for (const call of vi.mocked(listen).mock.calls) {
      if (call[0] === event) (call[1] as (e: { payload: unknown }) => void)({ payload });
    }
  }
  changed() {
    act(() => this.emit("sessions-changed", [...this.rows]));
  }
  // ── Another client, over the control socket ──
  agentOpens(id: string) {
    this.rows.push(row(id));
    this.active = id;
    this.changed();
  }
  agentSelects(id: string) {
    this.active = id;
  }
  agentCloses(id: string) {
    this.rows = this.rows.filter((r) => r.id !== id);
    // A hash map's idea of "next": not the first row the window lists.
    if (this.active === id) this.active = this.rows[this.rows.length - 1]?.id ?? null;
    this.changed();
  }
  // ── A device ──
  sends(id: string, data: string) {
    act(() => this.emit("serial-rx", { sessionId: id, data }));
  }
  status(id: string, extra: object) {
    const { port, connected } = this.rows.find((r) => r.id === id)!;
    act(() => this.emit("session-status", { sessionId: id, port, connected, ...extra }));
  }

  invoke = async (cmd: string, args: any = {}): Promise<unknown> => {
    const target = args?.sessionId ?? this.active;
    const reaches = (what: string) => void this.reached.push(`${target} ${what}`);
    switch (cmd) {
      case "get_settings":
        return { ...SETTINGS };
      case "list_sessions":
        return [...this.rows];
      case "connect": {
        const id = args.port.replace("/dev/tty-", "");
        this.rows.push(row(id));
        this.active = id;
        this.emit("sessions-changed", [...this.rows]);
        return id;
      }
      case "close_session":
        this.agentCloses(args.sessionId);
        return null;
      case "select_session":
        if (args.sessionId) this.active = args.sessionId;
        return null;
      case "get_auto_reconnect":
        return false;
      case "macro_list":
        return [{ id: "m1", name: "reboot", actions: [], shortcut_number: 1 }];
      case "log_status":
        return { active: this.logging.has(target), path: null };
      case "log_start":
        this.logging.add(target);
        return reaches(cmd);
      case "log_stop":
        this.logging.delete(target);
        return reaches(cmd);
      case "send_data":
        return reaches(args.data);
      case "send_break":
      case "set_dtr":
      case "set_rts":
      case "send_file":
      case "macro_run":
      case "transfer_start":
      case "set_auto_reconnect":
      case "hex_clear":
        return reaches(cmd);
      case "list_ports":
        return [{ path: "/dev/tty-c", name: "c" }];
      default:
        return [];
    }
  };
}

let backend: Backend;

beforeEach(() => {
  vi.clearAllMocks();
  __resetSettingsSync();
  xterm.all.length = 0;
  backend = new Backend();
  vi.mocked(listen).mockResolvedValue(() => {});
  vi.mocked(invoke).mockImplementation(backend.invoke as typeof invoke);
});

/** The terminal on screen: attached and in no hidden box. */
function shown() {
  const visible = xterm.all.filter((term) => {
    if (term.disposed || !term.host?.isConnected) return false;
    const container = screen.getByTestId("terminal-container");
    for (let el = term.host; el && el !== container; el = el.parentElement) {
      if (el.style.display === "none") return false;
    }
    return true;
  });
  expect(visible, "exactly one terminal is on screen").toHaveLength(1);
  return visible[0];
}

const type = (data: string) => act(() => shown().type(data));
const sessionRow = (id: string) => screen.getByTestId(`sidebar-session-${id}`);
const select = async (id: string) => {
  fireEvent.click(sessionRow(id));
  await act(async () => {});
};

/** Render with these sessions open; the first is on screen. */
async function renderWith(...ids: string[]) {
  backend.rows = ids.map(row);
  backend.active = ids[0] ?? null;
  render(<App />);
  if (ids.length) await waitFor(() => expect(sessionRow(ids[0])).toBeInTheDocument());
  await act(async () => {});
  backend.reached = [];
}

describe("input goes to the device on screen (gh #357)", () => {
  const byAnotherClient: Array<[string, () => void]> = [
    ["opens a session", () => backend.agentOpens("c")],
    ["selects the other one", () => backend.agentSelects("b")],
  ];

  it.each(byAnotherClient)("after another client %s", async (_what, happens) => {
    await renderWith("a", "b");
    happens();
    await act(async () => {});

    type("reboot\r");
    expect(backend.reached).toEqual(["a reboot\r"]);
  });

  it("after another client closes the one on screen, of three", async () => {
    await renderWith("a", "b", "c");
    await select("b");
    backend.reached = [];
    const closed = shown();

    backend.agentCloses("b");
    await act(async () => {});

    // The window falls back to the first, and the backend has been told so.
    expect(sessionRow("a").className).toContain("selected");
    type("x");
    expect(backend.reached).toEqual(["a x"]);
    expect(backend.active).toBe("a");
    expect(shown()).not.toBe(closed);
  });

  it("holds for every control that acts on a session", async () => {
    vi.mocked(openFile).mockResolvedValue("/tmp/file.bin" as never);
    vi.mocked(saveFile).mockResolvedValue("/tmp/file.log" as never);
    await renderWith("a", "b");
    backend.agentOpens("c");
    await act(async () => {});

    fireEvent.click(screen.getByTitle(/break/i));
    fireEvent.click(screen.getByRole("button", { name: "DTR" }));
    fireEvent.click(screen.getByRole("button", { name: "RTS" }));
    fireEvent.click(screen.getByTestId("auto-reconnect-toggle"));
    fireEvent.click(screen.getByTestId("send-file-btn"));
    await waitFor(() => expect(backend.reached.some((r) => r.endsWith("send_file"))).toBe(true));
    fireEvent.click(screen.getByTestId("log-toggle"));
    await waitFor(() => expect(backend.reached.some((r) => r.endsWith("log_start"))).toBe(true));

    fireEvent.click(screen.getByTestId("macro-toggle"));
    const macros = await screen.findByTestId("macro-list");
    fireEvent.click(await within(macros).findByTitle(/run/i));

    fireEvent.click(screen.getByTestId("transfer-btn"));
    fireEvent.click(await screen.findByTestId("transfer-choose-path"));
    await waitFor(() => expect(screen.getByTestId("transfer-start")).toBeEnabled());
    fireEvent.click(screen.getByTestId("transfer-start"));

    await waitFor(() => expect(backend.reached).toHaveLength(8));
    expect([...backend.reached].sort()).toEqual(
      [
        "a log_start",
        "a macro_run",
        "a send_break",
        "a send_file",
        "a set_auto_reconnect",
        "a set_dtr",
        "a set_rts",
        "a transfer_start",
      ].sort()
    );
  });

  it("polls the modem lines, hex view and decoder of the session on screen", async () => {
    await renderWith("a", "b");
    fireEvent.click(screen.getByTestId("hex-view-toggle"));
    fireEvent.click(screen.getByTestId("decoder-toggle"));
    vi.mocked(invoke).mockClear();
    await select("b");

    for (const cmd of ["modem_status", "hex_dump", "decoder_list", "decoder_messages"]) {
      const calls = vi.mocked(invoke).mock.calls.filter((c) => c[0] === cmd);
      expect(calls.length, cmd).toBeGreaterThan(0);
      for (const call of calls) expect(call[1], cmd).toMatchObject({ sessionId: "b" });
    }
  });

  it("a file picked for one session is sent to it after switching to another", async () => {
    let pick: (path: string) => void = () => {};
    vi.mocked(openFile).mockReturnValue(new Promise((r) => (pick = r as never)) as never);
    await renderWith("a", "b");
    fireEvent.click(screen.getByTestId("send-file-btn"));
    await waitFor(() => expect(openFile).toHaveBeenCalled());
    await select("b");
    await act(async () => pick("/tmp/firmware.bin"));
    await waitFor(() => expect(backend.reached).toEqual(["a send_file"]));
  });
});

describe("each session has its own terminal (gh #358)", () => {
  it("shows what arrived in the background when switched to", async () => {
    await renderWith("a", "b");
    backend.sends("a", "from a");
    backend.sends("b", "from b, unseen");
    expect(shown().text).toContain("from a");
    expect(shown().text).not.toContain("from b");

    await select("b");
    expect(shown().text).toContain("from b, unseen");
    expect(shown().text).not.toContain("from a");

    await select("a");
    expect(shown().text).toContain("from a");
  });

  it("keeps the first bytes, sent before the window knew the session", async () => {
    await renderWith("a");
    backend.sends("b", "BOOT rom v1");
    backend.agentOpens("b");
    await select("b");
    expect(shown().text).toContain("BOOT rom v1");
  });

  it("keeps the first bytes of a session opened from this window", async () => {
    await renderWith("a");
    const connect = backend.invoke;
    vi.mocked(invoke).mockImplementation((async (cmd: string, args: any) => {
      const result = await connect(cmd, args);
      if (cmd === "connect") backend.emit("serial-rx", { sessionId: result, data: "BOOT" });
      return result;
    }) as typeof invoke);

    await openFromDialog();
    await waitFor(() => expect(sessionRow("c")).toBeInTheDocument());
    expect(shown().text).toBe("BOOT");
  });

  it("keeps counters, log state and echo per session", async () => {
    backend.logging.add("a");
    await renderWith("a", "b");
    backend.status("a", { bytes_sent: 1, bytes_received: 11, logging: true });
    backend.status("b", { bytes_sent: 2, bytes_received: 22, logging: false });
    fireEvent.click(screen.getByTestId("echo-toggle"));

    const state = () => ({
      rx: screen.getByTestId("rx-counter").textContent,
      logging: screen.getByTestId("log-toggle").className.includes("active"),
      echo: screen.getByTestId("echo-toggle").getAttribute("aria-pressed"),
    });
    expect(state()).toEqual({ rx: expect.stringContaining("11"), logging: true, echo: "true" });
    type("x");
    expect(shown().text).toBe("x");

    await select("b");
    expect(state()).toMatchObject({ rx: expect.stringContaining("22"), logging: false });

    await select("a");
    expect(state()).toEqual({ rx: expect.stringContaining("11"), logging: true, echo: "true" });
  });

  it("asks for the log state of a session it switches to", async () => {
    await renderWith("a", "b");
    backend.logging.add("b"); // started by another client
    await select("b");
    await waitFor(() =>
      expect(screen.getByTestId("log-toggle").className).toContain("active")
    );
  });

  it("disposes a closed session's terminal and drops its late output", async () => {
    await renderWith("a", "b");
    backend.sends("b", "alive");
    const b = xterm.all.find((term) => term.text.includes("alive"));
    expect(b, "b buffers in the background").toBeDefined();

    backend.agentCloses("b");
    expect(b.disposed).toBe(true);
    const count = xterm.all.length;
    backend.sends("b", "late");
    expect(xterm.all).toHaveLength(count);
  });

  it("applies font and theme changes to every terminal, open and future", async () => {
    await renderWith("a", "b");
    backend.sends("b", "x");
    const before = xterm.all.filter((term) => !term.disposed);
    expect(before.length).toBeGreaterThan(1);
    const themes = before.map((term) => term.options.theme);

    act(() =>
      backend.emit("settings-changed", {
        ...SETTINGS,
        font_size: 22,
        scrollback: 77,
        theme: "light",
        mode: "light",
      })
    );
    backend.sends("c", "new one");
    const live = xterm.all.filter((term) => !term.disposed);
    expect(live.length).toBe(before.length + 1);
    for (const term of live) {
      expect(term.options).toMatchObject({ fontSize: 22, scrollback: 77 });
    }
    before.forEach((term, i) => expect(term.options.theme).not.toBe(themes[i]));
  });
});

async function openFromDialog() {
  fireEvent.click(screen.getAllByRole("button", { name: /new connection/i })[0]);
  const port = await screen.findByTestId("serial-port-select");
  await waitFor(() => expect(port).toHaveTextContent("tty-c"));
  fireEvent.change(port, { target: { value: "/dev/tty-c" } });
  fireEvent.click(screen.getByTestId("connect-btn"));
  await act(async () => {});
}

describe("focus follows the user into the terminal (gh #357)", () => {
  const terminalHasFocus = () => shown().host.contains(document.activeElement);

  it("after connecting", async () => {
    await renderWith();
    await openFromDialog();
    await waitFor(() => expect(terminalHasFocus()).toBe(true));
  });

  it("after selecting a session", async () => {
    await renderWith("a", "b");
    await select("b");
    expect(terminalHasFocus()).toBe(true);
  });

  it("after closing a dialog", async () => {
    await renderWith("a");
    const settings = screen.getByTestId("settings-open");
    settings.focus();
    fireEvent.click(settings);
    fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(terminalHasFocus()).toBe(true));
  });

  // The next keystroke would otherwise go to a device the user did not choose.
  it("but not when another client closes the session being typed into", async () => {
    await renderWith("a", "b");
    await select("b");
    backend.agentCloses("b");
    await act(async () => {});
    expect(terminalHasFocus()).toBe(false);
  });
});

describe("the folder a shell sends (gh #445)", () => {
  it("is reported for the session it came from, on screen or not, and only the last of many", async () => {
    await renderWith("a", "b");
    backend.sends("b", "$ ");
    const osc7 = (xterm.all.find((term) => term.text === "$ ") as any).osc[7];
    vi.useFakeTimers();
    try {
      for (let i = 0; i < 1000; i++) osc7(`file://web/srv/${i}`);
      osc7("not a folder");
      vi.advanceTimersByTime(1000);
      osc7("file:///tmp");
      vi.advanceTimersByTime(1000);
    } finally {
      vi.useRealTimers();
    }
    const reports = vi.mocked(invoke).mock.calls.filter((c) => c[0] === "report_folder");
    expect(reports.map((c) => c[1])).toEqual([
      { sessionId: "b", host: "web", path: "/srv/999" },
      { sessionId: "b", host: "", path: "/tmp" },
    ]);
  });
});
