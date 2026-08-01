import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import App from "../App";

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
    onResize = vi.fn();
    write = vi.fn();
    writeln = vi.fn();
    dispose = vi.fn();
    clear = vi.fn();
    reset = vi.fn();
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

describe("App", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders without crashing", () => {
    render(<App />);
  });

  it("shows the sidebar with Sessions title", () => {
    render(<App />);
    expect(screen.getByText("Sessions")).toBeInTheDocument();
  });

  it("shows the status bar with Disconnected", () => {
    render(<App />);
    expect(screen.getByText("Disconnected")).toBeInTheDocument();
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

        // Detach — a one-shot `binate send` would otherwise flicker invisibly.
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
});
