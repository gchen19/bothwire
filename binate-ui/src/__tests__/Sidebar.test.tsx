import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import Sidebar from "../components/Sidebar";

describe("Sidebar", () => {
  const defaultProps = {
    sessions: [],
    selectedSessionId: null,
    onSelectSession: vi.fn(),
    onCloseSession: vi.fn(),
    onNewConnection: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders the sidebar", () => {
    render(<Sidebar {...defaultProps} />);
    expect(screen.getByText("Sessions")).toBeInTheDocument();
  });

  it("shows New Connection button", () => {
    render(<Sidebar {...defaultProps} />);
    const btn = screen.getByTitle("New Connection");
    expect(btn).toBeInTheDocument();
  });

  it("shows empty state when no sessions", () => {
    render(<Sidebar {...defaultProps} />);
    expect(screen.getByText("No active sessions")).toBeInTheDocument();
  });

  it("renders a session entry", () => {
    const sessions = [
      { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
    ];
    render(<Sidebar {...defaultProps} sessions={sessions} />);
    expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument();
    expect(screen.getByText("115200 baud")).toBeInTheDocument();
  });

  it("highlights the selected session", () => {
    const sessions = [
      { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
    ];
    const { container } = render(
      <Sidebar {...defaultProps} sessions={sessions} selectedSessionId="1" />
    );
    const sessionEl = container.querySelector(".sidebar-session.selected");
    expect(sessionEl).not.toBeNull();
  });

  it("calls onSelectSession when clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    const sessions = [
      { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
    ];
    render(<Sidebar {...defaultProps} sessions={sessions} />);
    await user.click(screen.getByText("/dev/ttyUSB0"));
    expect(defaultProps.onSelectSession).toHaveBeenCalledWith("1");
  });

  it("calls onNewConnection when + button clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<Sidebar {...defaultProps} />);
    await user.click(screen.getByTitle("New Connection"));
    expect(defaultProps.onNewConnection).toHaveBeenCalled();
  });

  // gh #179 — a dropped session has to be distinguishable by more than the
  // icon's color.
  describe("disconnected sessions", () => {
    const dropped = [
      { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: false },
    ];

    it("marks the row disconnected", () => {
      const { container } = render(
        <Sidebar {...defaultProps} sessions={dropped} />
      );
      const row = container.querySelector(".sidebar-session");
      expect(row).toHaveAttribute("data-connected", "false");
      expect(row).toHaveClass("disconnected");
    });

    it("labels the row so the state is readable, not just visual", () => {
      render(<Sidebar {...defaultProps} sessions={dropped} />);
      expect(screen.getByTitle("Disconnected")).toBeInTheDocument();
    });

    it("leaves connected rows unmarked", () => {
      const live = [
        { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      ];
      const { container } = render(
        <Sidebar {...defaultProps} sessions={live} />
      );
      const row = container.querySelector(".sidebar-session");
      expect(row).toHaveAttribute("data-connected", "true");
      expect(row).not.toHaveClass("disconnected");
    });

    it("keeps the session selectable after it drops", async () => {
      const { userEvent } = await import("@testing-library/user-event");
      const user = userEvent.setup();
      render(<Sidebar {...defaultProps} sessions={dropped} />);
      await user.click(screen.getByText("/dev/ttyUSB0"));
      expect(defaultProps.onSelectSession).toHaveBeenCalledWith("1");
    });
  });

  // gh #182
  describe("driven sessions", () => {
    it("marks a session an outside client is driving", () => {
      const sessions = [
        { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true, driven: true },
      ];
      const { container } = render(<Sidebar {...defaultProps} sessions={sessions} />);
      expect(screen.getByTestId("session-driven-1")).toBeInTheDocument();
      expect(container.querySelector(".sidebar-session")).toHaveAttribute(
        "data-driven",
        "true"
      );
    });

    it("leaves an undriven session unmarked", () => {
      const sessions = [
        { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      ];
      const { container } = render(<Sidebar {...defaultProps} sessions={sessions} />);
      expect(screen.queryByTestId("session-driven-1")).not.toBeInTheDocument();
      expect(container.querySelector(".sidebar-session")).toHaveAttribute(
        "data-driven",
        "false"
      );
    });
  });
});
