import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import TabStrip from "../components/TabStrip";
import type { SessionInfo } from "../components/Sidebar";

const sessions: SessionInfo[] = [
  { id: "1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
  { id: "2", sessionType: "serial", portName: "/dev/ttyUSB1", baudRate: 9600, connected: false },
];

describe("TabStrip", () => {
  const defaultProps = {
    sessions,
    selectedSessionId: "1",
    onSelectSession: vi.fn(),
    onCloseSession: vi.fn(),
    onNewConnection: vi.fn(),
    onRenameSession: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders a tab per session", () => {
    render(<TabStrip {...defaultProps} />);
    expect(screen.getByText("/dev/ttyUSB0")).toBeInTheDocument();
    expect(screen.getByText("/dev/ttyUSB1")).toBeInTheDocument();
  });

  it("marks the selected tab", () => {
    const { container } = render(<TabStrip {...defaultProps} />);
    const selected = container.querySelector(".tab.selected");
    expect(selected).not.toBeNull();
    expect(selected?.getAttribute("data-testid")).toBe("tab-1");
  });

  it("calls onSelectSession when a tab is clicked", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.click(screen.getByText("/dev/ttyUSB1"));
    expect(defaultProps.onSelectSession).toHaveBeenCalledWith("2");
  });

  it("calls onCloseSession when the close button is clicked (without switching)", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.click(screen.getByTestId("tab-close-2"));
    expect(defaultProps.onCloseSession).toHaveBeenCalledWith("2");
    expect(defaultProps.onSelectSession).not.toHaveBeenCalled();
  });

  it("calls onNewConnection from the + button", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.click(screen.getByTestId("tab-new-connection"));
    expect(defaultProps.onNewConnection).toHaveBeenCalled();
  });

  it("shows a context menu with Rename and Close on right-click", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.pointer({ keys: "[MouseRight]", target: screen.getByTestId("tab-1") });
    expect(screen.getByTestId("context-menu")).toBeInTheDocument();
    expect(screen.getByText("Rename")).toBeInTheDocument();
    expect(screen.getByText("Close")).toBeInTheDocument();
  });

  it("closes a session via the context menu", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.pointer({ keys: "[MouseRight]", target: screen.getByTestId("tab-2") });
    await user.click(screen.getByText("Close"));
    expect(defaultProps.onCloseSession).toHaveBeenCalledWith("2");
  });

  it("renames a session on double-click + Enter", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.dblClick(screen.getByText("/dev/ttyUSB0"));
    const input = screen.getByTestId("tab-rename-input-1");
    await user.clear(input);
    await user.type(input, "Arduino{Enter}");
    expect(defaultProps.onRenameSession).toHaveBeenCalledWith("1", "Arduino");
  });

  it("cancels rename on Escape without calling onRenameSession", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} />);
    await user.dblClick(screen.getByText("/dev/ttyUSB0"));
    const input = screen.getByTestId("tab-rename-input-1");
    await user.type(input, "Nope{Escape}");
    expect(defaultProps.onRenameSession).not.toHaveBeenCalled();
  });

  it("prefers customName over portName for the label", () => {
    const named: SessionInfo[] = [
      { id: "1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true, customName: "Sensor Board" },
    ];
    render(<TabStrip {...defaultProps} sessions={named} />);
    expect(screen.getByText("Sensor Board")).toBeInTheDocument();
    expect(screen.queryByText("/dev/ttyUSB0")).not.toBeInTheDocument();
  });

  // ── Modbus connections are first-class sessions (gh #191) ───────────────

  const modbusTabs: SessionInfo[] = [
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

  it("renders a tab for Modbus client and server sessions", () => {
    render(<TabStrip {...defaultProps} sessions={modbusTabs} selectedSessionId="mb-1" />);
    expect(screen.getByText("PLC #7")).toBeInTheDocument();
    expect(screen.getByText("Simulator")).toBeInTheDocument();
    expect(screen.getByTestId("tab-mb-1").getAttribute("data-session-type")).toBe(
      "modbus"
    );
    expect(
      screen.getByTestId("tab-mb-srv").getAttribute("data-session-type")
    ).toBe("modbus-server");
  });

  it("puts the transport + endpoint in the Modbus tab tooltip", () => {
    render(<TabStrip {...defaultProps} sessions={modbusTabs} selectedSessionId="mb-1" />);
    expect(screen.getByTestId("tab-mb-1").getAttribute("title")).toBe(
      "PLC #7 — RTU /dev/cu.usbserial-X @ 19200"
    );
  });

  it("selects and closes a Modbus tab", async () => {
    const user = userEvent.setup();
    render(<TabStrip {...defaultProps} sessions={modbusTabs} selectedSessionId="mb-1" />);

    await user.click(screen.getByText("Simulator"));
    expect(defaultProps.onSelectSession).toHaveBeenCalledWith("mb-srv");

    await user.click(screen.getByTestId("tab-close-mb-1"));
    expect(defaultProps.onCloseSession).toHaveBeenCalledWith("mb-1");
  });

  // gh #179 — same treatment as the sidebar, so the tabs layout doesn't lose
  // the signal.
  describe("disconnected sessions", () => {
    const dropped: SessionInfo[] = [
      { id: "1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: false },
    ];

    it("marks the tab disconnected", () => {
      render(<TabStrip {...defaultProps} sessions={dropped} />);
      const tab = screen.getByTestId("tab-1");
      expect(tab).toHaveAttribute("data-connected", "false");
      expect(tab).toHaveClass("disconnected");
    });

    it("says so in the tooltip alongside the label", () => {
      render(<TabStrip {...defaultProps} sessions={dropped} />);
      expect(screen.getByTestId("tab-1")).toHaveAttribute(
        "title",
        "/dev/ttyUSB0 — Disconnected"
      );
    });

    it("leaves connected tabs unmarked", () => {
      const live: SessionInfo[] = [
        { id: "1", sessionType: "serial", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true },
      ];
      render(<TabStrip {...defaultProps} sessions={live} />);
      const tab = screen.getByTestId("tab-1");
      expect(tab).toHaveAttribute("data-connected", "true");
      expect(tab).not.toHaveClass("disconnected");
      expect(tab).toHaveAttribute("title", "/dev/ttyUSB0");
    });
  });

  // gh #445
  describe("the folder of a shell", () => {
    const folder = { path: "/home/ann/projects/firmware/src", label: "~/projects/firmware/src" };
    const shell: SessionInfo = {
      id: "sh",
      sessionType: "shell",
      portName: "Local Shell",
      baudRate: 0,
      connected: true,
      folder,
    };
    const ssh: SessionInfo = { ...shell, id: "ssh", sessionType: "ssh", portName: "ann@web" };

    it("is the label of the tab, and in full its tooltip", () => {
      render(<TabStrip {...defaultProps} sessions={[shell]} />);
      expect(screen.getByTestId("tab-sh")).toHaveTextContent(/^…\/firmware\/src$/);
      expect(screen.getByTestId("tab-sh")).toHaveAttribute(
        "title",
        "Local Shell — /home/ann/projects/firmware/src"
      );
    });

    it("comes after the host of an SSH session", () => {
      render(<TabStrip {...defaultProps} sessions={[ssh]} />);
      expect(screen.getByText("ann@web")).toBeInTheDocument();
      expect(screen.getByText("…/firmware/src")).toBeInTheDocument();
    });

    it("gives way to the user's name", () => {
      render(<TabStrip {...defaultProps} sessions={[{ ...shell, customName: "Build" }]} />);
      expect(screen.getByTestId("tab-sh")).toHaveTextContent(/^Build$/);
    });

    it.each(["{Enter}", "{Escape}", "{Tab}"])(
      "is not made a name by a rename that changes nothing and ends with %s",
      async (key) => {
        const user = userEvent.setup();
        render(<TabStrip {...defaultProps} sessions={[shell]} />);
        screen.getByTestId("tab-sh").focus();
        await user.keyboard("{F2}");
        expect(screen.getByTestId("tab-rename-input-sh")).toHaveValue("…/firmware/src");
        await user.keyboard(key);
        expect(screen.queryByTestId("tab-rename-input-sh")).not.toBeInTheDocument();
        expect(defaultProps.onRenameSession).not.toHaveBeenCalled();
      }
    );

    it("is left out when an SSH session is renamed", async () => {
      const user = userEvent.setup();
      render(<TabStrip {...defaultProps} sessions={[ssh]} />);
      await user.dblClick(screen.getByText("ann@web"));
      const input = screen.getByTestId("tab-rename-input-ssh");
      expect(input).toHaveValue("ann@web");
      await user.clear(input);
      await user.type(input, "Web{Enter}");
      expect(defaultProps.onRenameSession).toHaveBeenCalledWith("ssh", "Web");
    });
  });
});
