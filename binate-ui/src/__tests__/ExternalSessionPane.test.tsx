import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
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
