import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, waitFor, act, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import ActivityPanel from "../components/ActivityPanel";

const { mockSave } = vi.hoisted(() => ({ mockSave: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: mockSave, open: vi.fn() }));

const mockInvoke = vi.mocked(invoke);
const mockListen = vi.mocked(listen);

const entry = (over: Partial<Record<string, unknown>> = {}) => ({
  timestamp: 1_700_000_000_000,
  action: "send",
  client: "bothwire (pid 7)",
  detail: "14 B",
  ok: true,
  ...over,
});

/** Hand the component a `session-activity` listener we can fire by hand. */
function captureListener() {
  const handlers: Array<(e: { payload: unknown }) => void> = [];
  mockListen.mockImplementation(((_name: string, handler: (e: { payload: unknown }) => void) => {
    handlers.push(handler);
    return Promise.resolve(() => {});
  }) as typeof listen);
  return handlers;
}

describe("ActivityPanel (gh #230)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    captureListener();
    mockInvoke.mockResolvedValue({ entries: [] } as never);
  });
  afterEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockResolvedValue([] as never);
  });

  it("backfills the selected session's log on open", async () => {
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === "session_activity"
        ? Promise.resolve({ entries: [entry(), entry({ action: "send_break", detail: null })] })
        : Promise.resolve({})) as never);

    render(<ActivityPanel sessionId="s1" />);

    await waitFor(() =>
      expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(2)
    );
    expect(screen.getAllByText("bothwire (pid 7)")).toHaveLength(2);
    // Scoped to the session, not the global command.
    const cmds = mockInvoke.mock.calls.map((c) => c[0]);
    expect(cmds).toContain("session_activity");
    expect(cmds).not.toContain("all_sessions_activity");
  });

  it("backfill is not optional — the ring predates the panel being opened", async () => {
    // The event stream alone would show nothing until the next write.
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === "session_activity"
        ? Promise.resolve({ entries: [entry({ action: "attach" })] })
        : Promise.resolve({})) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getByText("attach")).toBeInTheDocument());
  });

  it("switching to All sessions re-scopes to the global command", async () => {
    mockInvoke.mockImplementation(((cmd: string) => {
      if (cmd === "session_activity") return Promise.resolve({ entries: [entry()] });
      if (cmd === "all_sessions_activity")
        return Promise.resolve({
          entries: [entry({ session_label: "/dev/ttyUSB0" }), entry({ session_label: "/dev/ttyUSB1" })],
        });
      return Promise.resolve({});
    }) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1));

    fireEvent.click(screen.getByTestId("activity-scope-all"));

    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(2));
    // Each row names its session — the point of the global feed.
    const labels = screen.getAllByTestId("activity-entry-session").map((e) => e.textContent);
    expect(labels).toEqual(["/dev/ttyUSB0", "/dev/ttyUSB1"]);
  });

  it("refreshes when the session-activity event fires for this session", async () => {
    const handlers = captureListener();
    let count = 1;
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === "session_activity"
        ? Promise.resolve({ entries: Array.from({ length: count }, () => entry()) })
        : Promise.resolve({})) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1));

    count = 3;
    await act(async () => {
      handlers.forEach((h) => h({ payload: { sessionId: "s1", entries: [] } }));
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(3));
  });

  it("ignores an event for a different session", async () => {
    const handlers = captureListener();
    let count = 1;
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === "session_activity"
        ? Promise.resolve({ entries: Array.from({ length: count }, () => entry()) })
        : Promise.resolve({})) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1));

    count = 9;
    await act(async () => {
      handlers.forEach((h) => h({ payload: { sessionId: "someone-else", entries: [] } }));
      await Promise.resolve();
    });
    // Still 1 — a refresh would have made it 9.
    expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1);
  });

  it("exports what is on screen, with the session label for the global feed", async () => {
    mockSave.mockResolvedValue("/tmp/activity.log");
    mockInvoke.mockImplementation(((cmd: string) => {
      if (cmd === "all_sessions_activity")
        return Promise.resolve({ entries: [entry({ session_label: "/dev/ttyUSB0" })] });
      if (cmd === "session_activity") return Promise.resolve({ entries: [entry()] });
      return Promise.resolve({});
    }) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1));
    fireEvent.click(screen.getByTestId("activity-scope-all"));
    await waitFor(() =>
      expect(screen.getAllByTestId("activity-entry-session")).toHaveLength(1)
    );

    await act(async () => {
      fireEvent.click(screen.getByTestId("activity-export"));
      await Promise.resolve();
    });

    await waitFor(() => {
      const call = mockInvoke.mock.calls.find((c) => c[0] === "save_activity_report");
      expect(call, "save_activity_report was never invoked").toBeDefined();
      const args = call![1] as Record<string, unknown>;
      expect(args.path).toBe("/tmp/activity.log");
      expect(args.includeHtml).toBe(true);
      const rows = args.entries as Array<Record<string, unknown>>;
      expect(rows).toHaveLength(1);
      expect(rows[0].sessionLabel).toBe("/dev/ttyUSB0");
      expect(rows[0].client).toBe("bothwire (pid 7)");
    });
  });

  it("export is disabled with nothing to save, and a cancelled dialog writes nothing", async () => {
    mockSave.mockResolvedValue(null);
    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getByTestId("activity-panel-empty")).toBeInTheDocument());
    expect(screen.getByTestId("activity-export")).toBeDisabled();
    expect(mockInvoke.mock.calls.some((c) => c[0] === "save_activity_report")).toBe(false);
  });

  it("surfaces a failed export rather than only logging it", async () => {
    mockSave.mockResolvedValue("/tmp/activity.log");
    mockInvoke.mockImplementation(((cmd: string) => {
      if (cmd === "session_activity") return Promise.resolve({ entries: [entry()] });
      if (cmd === "save_activity_report") return Promise.reject(new Error("disk full"));
      return Promise.resolve({});
    }) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getAllByTestId("activity-panel-entry")).toHaveLength(1));

    await act(async () => {
      fireEvent.click(screen.getByTestId("activity-export"));
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(screen.getByTestId("activity-error")).toHaveTextContent(/disk full/)
    );
  });

  // gh #267: a command answering with an unexpected shape must render nothing,
  // not put a non-array into state. `[].entries` is a *function*, which React's
  // setter calls as an updater and which throws from inside `useState`.
  it.each([
    ["an array", []],
    ["null", null],
    ["a bare true", true],
    ["entries that is not an array", { entries: "nope" }],
  ])("survives %s from the backend", async (_label, response) => {
    mockInvoke.mockImplementation(((cmd: string) =>
      cmd === "session_activity" ? Promise.resolve(response) : Promise.resolve({})) as never);

    render(<ActivityPanel sessionId="s1" />);
    await waitFor(() => expect(screen.getByTestId("activity-panel")).toBeInTheDocument());
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId("activity-panel-empty")).toBeInTheDocument();
  });
});
