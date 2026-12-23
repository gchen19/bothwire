import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, act, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ExternalSessionPane from "../components/ExternalSessionPane";
import Sidebar, { type SessionInfo } from "../components/Sidebar";

const external = (over: Partial<SessionInfo> = {}): SessionInfo => ({
  id: "9f1c8f8e-0000-4000-8000-000000000001",
  sessionType: "serial",
  portName: "/dev/ttyUSB0",
  baudRate: 0,
  connected: true,
  external: true,
  externalHost: "direct",
  externalPid: 4242,
  bytesSent: 12,
  bytesReceived: 34,
  clientCount: 1,
  subtitle: "headless · pid 4242",
  ...over,
});

describe("ExternalSessionPane (gh #186)", () => {
  it("names the owner and the pid needed to find it", () => {
    render(<ExternalSessionPane session={external()} />);
    expect(screen.getByTestId("external-session-pane")).toBeInTheDocument();
    expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument();
    expect(screen.getByText("4242")).toBeInTheDocument();
    expect(screen.getByText(/Headless session/)).toBeInTheDocument();
  });

  /** Busy / paused / wedged is a state worth showing, not hiding. */
  it("flags an unresponsive session", () => {
    render(<ExternalSessionPane session={external({ unresponsive: true })} />);
    expect(screen.getByTestId("external-session-unresponsive")).toBeInTheDocument();
  });

  /**
   * The pane is a monitor by default. Since gh #220 it *can* drive the session,
   * but only after an explicit "Take control" — so out of the box there is no
   * input, and the single button is the arming one.
   */
  it("offers no way to drive the session until control is taken", () => {
    const { container } = render(<ExternalSessionPane session={external()} />);
    expect(container.querySelectorAll("input, textarea")).toHaveLength(0);
    const buttons = Array.from(container.querySelectorAll("button"));
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toHaveAttribute("data-testid", "external-take-control");
  });
});

describe("Sidebar external rows (gh #186)", () => {
  const renderSidebar = (sessions: SessionInfo[], onClose = vi.fn()) =>
    render(
      <Sidebar
        sessions={sessions}
        selectedSessionId={sessions[0]?.id ?? null}
        onSelectSession={vi.fn()}
        onCloseSession={onClose}
        onNewConnection={vi.fn()}
      />
    );

  it("marks an external row", () => {
    const session = external();
    renderSidebar([session]);
    const row = screen.getByTestId(`sidebar-session-${session.id}`);
    expect(row.getAttribute("data-external")).toBe("true");
    expect(screen.getByTestId(`session-external-${session.id}`)).toBeInTheDocument();
  });

  /**
   * Criterion 3 on the issue, enforced at the only place a user could trip it:
   * this app must not offer to end a session it doesn't own.
   */
  it("has no close button on an external row", () => {
    const session = external();
    const { container } = renderSidebar([session]);
    expect(container.querySelector(".session-close")).toBeNull();
  });

  it("still closes locally-owned sessions", () => {
    const local: SessionInfo = {
      id: "local-1",
      sessionType: "serial",
      portName: "/dev/ttyUSB1",
      baudRate: 115200,
      connected: true,
    };
    const { container } = renderSidebar([local]);
    expect(container.querySelector(".session-close")).not.toBeNull();
  });
});

// ── Activity poll robustness (gh #267) ───────────────────────────────────────
//
// The pane polls `external_session_activity` on a 5 s timer against *another
// process*, so the response shape is not ours to assume. `result?.entries ?? []`
// looked safe and was not: `??` only catches null/undefined, and a response of
// `[]` yields `[].entries` — `Array.prototype.entries`, a **function**. React's
// state setter treats a function as an updater and calls it, throwing
// "Cannot convert undefined or null to object" from inside `useState`. Because
// the throw came from a timer callback it landed after the test that scheduled
// it, and took down the whole vitest run rather than one assertion.

describe("ExternalSessionPane: activity poll tolerates a bad response (gh #267)", () => {
  // Override the global setup's invoke per test rather than re-mocking the
  // module: a module-level mock here would replace it for the whole file and
  // break the gh #186 tests above, which rely on the setup's default.
  const mockInvoke = vi.mocked(invoke);
  // Restore the setup default rather than leaving a bare `vi.fn()`: this hook
  // runs *before* testing-library unmounts, and `useExternalFollow`'s cleanup
  // calls `invoke(...).catch(...)` — a mock returning `undefined` throws there.
  afterEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockResolvedValue([]);
  });

  // The exact value that crashed the run, plus the other shapes a far side
  // could plausibly return.
  it.each([
    ["an array (the crashing case — [].entries is a function)", []],
    ["null", null],
    ["undefined", undefined],
    ["a bare true", true],
    ["an object whose entries is not an array", { entries: "nope" }],
    ["an object with no entries at all", { clients: [] }],
  ])("survives %s", async (_label, response) => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === "external_session_activity"
        ? Promise.resolve(response)
        : Promise.resolve(undefined)
    );

    render(<ExternalSessionPane session={external()} />);
    expect(screen.getByTestId("external-session-pane")).toBeInTheDocument();

    // Let the poll's promise settle; a function reaching setActivity throws here.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Still mounted, and showing the empty state rather than a crash.
    expect(screen.getByTestId("activity-feed")).toBeInTheDocument();
    expect(screen.queryAllByTestId("activity-entry")).toHaveLength(0);
  });

  it("renders the entries when the response is well formed", async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === "external_session_activity"
        ? Promise.resolve({
            entries: [
              { timestamp: 1_700_000_000_000, action: "send", client: "bothwire (pid 7)", ok: true },
            ],
            clients: [],
          })
        : Promise.resolve(undefined)
    );

    render(<ExternalSessionPane session={external()} />);
    await waitFor(() =>
      expect(screen.getAllByTestId("activity-entry")).toHaveLength(1)
    );
  });
});
