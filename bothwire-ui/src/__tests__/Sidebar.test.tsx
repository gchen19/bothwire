import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, within, fireEvent } from "@testing-library/react";
import Sidebar, {
  SIDEBAR_DEFAULT_WIDTH,
  SIDEBAR_MAX_WIDTH,
  SIDEBAR_MIN_WIDTH,
  clampSidebarWidth,
  nextSidebarMode,
  normalizeSidebarMode,
} from "../components/Sidebar";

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

  // ── Modbus connections are first-class sessions (gh #191) ───────────────

  const modbusSessions = [
    {
      id: "mb-1",
      sessionType: "modbus",
      portName: "PLC #7",
      baudRate: 19200,
      connected: true,
      subtitle: "RTU /dev/cu.usbserial-X @ 19200",
    },
    {
      id: "mb-srv",
      sessionType: "modbus-server",
      portName: "Simulator",
      baudRate: 0,
      connected: true,
      subtitle: "TCP Server 127.0.0.1:5020",
    },
  ];

  it("lists a Modbus client session with its transport + endpoint subtitle", () => {
    render(<Sidebar {...defaultProps} sessions={[modbusSessions[0]]} />);
    expect(screen.getByText("PLC #7")).toBeInTheDocument();
    expect(
      screen.getByText("RTU /dev/cu.usbserial-X @ 19200")
    ).toBeInTheDocument();
    // Never falls through to the serial "N baud" subtitle.
    expect(screen.queryByText("19200 baud")).toBeNull();
    expect(
      screen.getByTestId("sidebar-session-mb-1").getAttribute("data-session-type")
    ).toBe("modbus");
  });

  it("lists a Modbus server/simulator session", () => {
    render(<Sidebar {...defaultProps} sessions={[modbusSessions[1]]} />);
    expect(screen.getByText("Simulator")).toBeInTheDocument();
    expect(screen.getByText("TCP Server 127.0.0.1:5020")).toBeInTheDocument();
    expect(
      screen
        .getByTestId("sidebar-session-mb-srv")
        .getAttribute("data-session-type")
    ).toBe("modbus-server");
  });

  it("shows Modbus sessions alongside serial ones (not 'No active sessions')", () => {
    const mixed = [
      { id: "1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      ...modbusSessions,
    ];
    render(<Sidebar {...defaultProps} sessions={mixed} />);
    expect(screen.queryByText("No active sessions")).toBeNull();
    expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument();
    expect(screen.getByText("PLC #7")).toBeInTheDocument();
    expect(screen.getByText("Simulator")).toBeInTheDocument();
  });

  it("selects and closes a Modbus session the same way as any other", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<Sidebar {...defaultProps} sessions={modbusSessions} />);

    await user.click(screen.getByText("PLC #7"));
    expect(defaultProps.onSelectSession).toHaveBeenCalledWith("mb-1");

    const entry = screen.getByTestId("sidebar-session-mb-1");
    await user.click(within(entry).getByTitle("Close session"));
    expect(defaultProps.onCloseSession).toHaveBeenCalledWith("mb-1");
  });

  // ── Tri-state pane (gh #192) ───────────────────────────────────────────────

  // gh #340: the menu item is wired now, and offered only where a profile fits.
  describe("Save as Profile", () => {
    const sessions = [
      { id: "s1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      { id: "sh", sessionType: "shell", portName: "Local Shell", baudRate: 0, connected: true },
    ];
    const openMenu = (id: string) =>
      fireEvent.contextMenu(screen.getByTestId(`sidebar-session-${id}`));

    it("is offered on a serial session and calls onSaveProfile with its id", () => {
      const onSaveProfile = vi.fn();
      render(<Sidebar {...defaultProps} sessions={sessions} onSaveProfile={onSaveProfile} />);
      openMenu("s1");
      fireEvent.click(screen.getByRole("menuitem", { name: "Save as Profile" }));
      expect(onSaveProfile).toHaveBeenCalledWith("s1");
    });

    it("is not offered on a session a profile can't describe", () => {
      render(<Sidebar {...defaultProps} sessions={sessions} onSaveProfile={vi.fn()} />);
      openMenu("sh");
      expect(screen.getByRole("menu")).toBeInTheDocument();
      expect(screen.queryByRole("menuitem", { name: "Save as Profile" })).not.toBeInTheDocument();
    });
  });

  describe("mode cycle helpers", () => {
    it("cycles expanded -> rail -> hidden -> expanded", () => {
      expect(nextSidebarMode("expanded")).toBe("rail");
      expect(nextSidebarMode("rail")).toBe("hidden");
      expect(nextSidebarMode("hidden")).toBe("expanded");
    });

    it("normalizes unknown or missing persisted modes to expanded", () => {
      expect(normalizeSidebarMode("rail")).toBe("rail");
      expect(normalizeSidebarMode("collapsed")).toBe("expanded");
      expect(normalizeSidebarMode(undefined)).toBe("expanded");
    });

    it("clamps widths to the resizable range", () => {
      expect(clampSidebarWidth(300)).toBe(300);
      expect(clampSidebarWidth(10)).toBe(SIDEBAR_MIN_WIDTH);
      expect(clampSidebarWidth(9000)).toBe(SIDEBAR_MAX_WIDTH);
      expect(clampSidebarWidth(NaN)).toBe(SIDEBAR_DEFAULT_WIDTH);
    });
  });

  describe("rail mode", () => {
    const sessions = [
      { id: "1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      { id: "2", portName: "/dev/ttyUSB1", baudRate: 9600, connected: false },
    ];

    it("renders one icon per session without the expanded list chrome", () => {
      render(<Sidebar {...defaultProps} sessions={sessions} mode="rail" />);
      expect(screen.getByTestId("sidebar-rail")).toBeInTheDocument();
      expect(screen.getByTestId("rail-session-1")).toBeInTheDocument();
      expect(screen.getByTestId("rail-session-2")).toBeInTheDocument();
      // Icon-only: no names, no subtitle, no "Sessions" header.
      expect(screen.queryByText("/dev/ttyUSB0")).not.toBeInTheDocument();
      expect(screen.queryByText("115200 baud")).not.toBeInTheDocument();
      expect(screen.queryByText("Sessions")).not.toBeInTheDocument();
      // …but the full name is still reachable as a tooltip/label.
      expect(screen.getByTestId("rail-session-1")).toHaveAttribute(
        "title",
        "/dev/ttyUSB0"
      );
    });

    it("shows connection state and selection", () => {
      const { container } = render(
        <Sidebar
          {...defaultProps}
          sessions={sessions}
          selectedSessionId="2"
          mode="rail"
        />
      );
      expect(screen.getByTestId("rail-session-2")).toHaveClass("selected");
      expect(screen.getByTestId("rail-session-1")).not.toHaveClass("selected");
      // Connected sessions get the accent icon class, disconnected ones don't.
      const icons = container.querySelectorAll(".sidebar-rail-session .session-icon");
      expect(icons[0].classList.contains("connected")).toBe(true);
      expect(icons[1].classList.contains("connected")).toBe(false);
    });

    it("switches sessions without expanding", async () => {
      const { userEvent } = await import("@testing-library/user-event");
      const user = userEvent.setup();
      render(<Sidebar {...defaultProps} sessions={sessions} mode="rail" />);
      await user.click(screen.getByTestId("rail-session-2"));
      expect(defaultProps.onSelectSession).toHaveBeenCalledWith("2");
    });

    it("still offers New Connection", async () => {
      const { userEvent } = await import("@testing-library/user-event");
      const user = userEvent.setup();
      render(<Sidebar {...defaultProps} sessions={sessions} mode="rail" />);
      await user.click(screen.getByTitle("New Connection"));
      expect(defaultProps.onNewConnection).toHaveBeenCalled();
    });

    it("asks to expand on double-click", () => {
      const onExpand = vi.fn();
      render(
        <Sidebar
          {...defaultProps}
          sessions={sessions}
          mode="rail"
          onExpand={onExpand}
        />
      );
      fireEvent.doubleClick(screen.getByTestId("sidebar-rail"));
      expect(onExpand).toHaveBeenCalled();
    });
  });

  describe("hidden mode", () => {
    it("renders nothing", () => {
      const { container } = render(<Sidebar {...defaultProps} mode="hidden" />);
      expect(container).toBeEmptyDOMElement();
    });
  });

  describe("resizing", () => {
    it("applies the given width", () => {
      render(<Sidebar {...defaultProps} width={310} />);
      expect(screen.getByTestId("sidebar")).toHaveStyle({ width: "310px" });
    });

    it("clamps an out-of-range persisted width", () => {
      render(<Sidebar {...defaultProps} width={5000} />);
      expect(screen.getByTestId("sidebar")).toHaveStyle({
        width: `${SIDEBAR_MAX_WIDTH}px`,
      });
    });

    it("reports live and committed widths while dragging the handle", () => {
      const onResize = vi.fn();
      const onResizeCommit = vi.fn();
      render(
        <Sidebar
          {...defaultProps}
          width={220}
          onResize={onResize}
          onResizeCommit={onResizeCommit}
        />
      );
      const handle = screen.getByTestId("sidebar-resizer");
      fireEvent.mouseDown(handle, { clientX: 220 });
      fireEvent.mouseMove(document, { clientX: 280 });
      expect(onResize).toHaveBeenLastCalledWith(280);
      // Past the maximum the width pins to the clamp rather than following.
      fireEvent.mouseMove(document, { clientX: 1000 });
      expect(onResize).toHaveBeenLastCalledWith(SIDEBAR_MAX_WIDTH);
      fireEvent.mouseUp(document, { clientX: 300 });
      expect(onResizeCommit).toHaveBeenCalledWith(300);
      // Listeners are torn down on mouseup.
      onResize.mockClear();
      fireEvent.mouseMove(document, { clientX: 400 });
      expect(onResize).not.toHaveBeenCalled();
    });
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

  // gh #445
  describe("the folder of a shell", () => {
    const folder = { path: "/home/ann/projects/firmware/src", label: "~/projects/firmware/src" };
    const shell = {
      id: "sh",
      sessionType: "shell",
      portName: "Local Shell",
      baudRate: 0,
      connected: true,
      folder,
    };
    const ssh = { ...shell, id: "ssh", sessionType: "ssh", portName: "ann@web" };
    const lines = (id: string) =>
      Array.from(
        screen.getByTestId(`sidebar-session-${id}`).querySelectorAll(".session-info span"),
        (el) => el.textContent
      );

    it("is the first line for a shell and the second for SSH", () => {
      render(<Sidebar {...defaultProps} sessions={[shell, ssh]} />);
      expect(lines("sh")).toEqual(["…/firmware/src", "Local Shell"]);
      expect(lines("ssh")).toEqual(["ann@web", "…/firmware/src"]);
      expect(screen.getByTestId("sidebar-session-ssh")).toHaveAttribute(
        "title",
        "ann@web — /home/ann/projects/firmware/src"
      );
    });

    it("has more room in a wider pane", () => {
      render(<Sidebar {...defaultProps} sessions={[shell]} width={400} />);
      expect(lines("sh")[0]).toBe("~/projects/firmware/src");
    });

    it("gives way to the user's name, and the host stays", () => {
      const named = [
        { ...shell, customName: "Build" },
        { ...ssh, customName: "Site" },
      ];
      render(<Sidebar {...defaultProps} sessions={named} />);
      expect(lines("sh")).toEqual(["Build", "Local Shell"]);
      expect(lines("ssh")).toEqual(["Site", "ann@web"]);
    });

    it("is read in full on the icon rail", () => {
      render(<Sidebar {...defaultProps} sessions={[shell]} mode="rail" />);
      expect(
        screen.getByRole("button", { name: "Local Shell — /home/ann/projects/firmware/src" })
      ).toBeInTheDocument();
    });
  });
});
