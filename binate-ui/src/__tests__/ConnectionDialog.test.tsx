import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ConnectionDialog from "../components/ConnectionDialog";

describe("ConnectionDialog", () => {
  const defaultProps = {
    open: true,
    onClose: vi.fn(),
    onConnect: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders when open", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("New Connection")).toBeInTheDocument();
  });

  it("does not render when closed", () => {
    render(<ConnectionDialog {...defaultProps} open={false} />);
    expect(screen.queryByText("New Connection")).not.toBeInTheDocument();
  });

  it("has Serial, SSH, and Shell tabs", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByTestId("tab-serial")).toBeInTheDocument();
    expect(screen.getByTestId("tab-ssh")).toBeInTheDocument();
    expect(screen.getByTestId("tab-shell")).toBeInTheDocument();
  });

  it("Serial tab is active by default", () => {
    render(<ConnectionDialog {...defaultProps} />);
    const serialTab = screen.getByTestId("tab-serial");
    expect(serialTab.className).toContain("active");
  });

  it("shows port dropdown on Serial tab", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Port")).toBeInTheDocument();
    expect(screen.getByText("Select port...")).toBeInTheDocument();
  });

  it("shows baud rate options", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Baud Rate")).toBeInTheDocument();
    expect(screen.getByText("9600")).toBeInTheDocument();
    expect(screen.getByText("115200")).toBeInTheDocument();
    expect(screen.getByText("921600")).toBeInTheDocument();
  });

  it("shows data bits dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Data Bits")).toBeInTheDocument();
  });

  it("shows parity dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Parity")).toBeInTheDocument();
  });

  it("shows flow control dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Flow Control")).toBeInTheDocument();
  });

  it("has Connect and Cancel buttons", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByTestId("connect-btn")).toBeInTheDocument();
    expect(screen.getByText("Cancel")).toBeInTheDocument();
  });

  it("Connect button is disabled when no port selected on Serial tab", () => {
    render(<ConnectionDialog {...defaultProps} />);
    const connectBtn = screen.getByTestId("connect-btn");
    expect(connectBtn).toBeDisabled();
  });

  it("calls onClose when Cancel is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);
    await user.click(screen.getByText("Cancel"));
    expect(defaultProps.onClose).toHaveBeenCalled();
  });

  it("has Save as Profile button on Serial tab", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByTestId("save-as-profile-btn")).toBeInTheDocument();
  });

  it("shows profile selector when profiles exist", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
      if (cmd === "profile_list") {
        return Promise.resolve([
          {
            id: "p1",
            name: "Arduino",
            port: "/dev/ttyUSB0",
            baud_rate: 9600,
            data_bits: 8,
            stop_bits: 1,
            parity: "none",
            flow_control: "none",
            last_used: null,
          },
        ]);
      }
      return Promise.resolve([]);
    });

    render(<ConnectionDialog {...defaultProps} />);

    await vi.waitFor(() => {
      expect(screen.getByTestId("profile-selector")).toBeInTheDocument();
      expect(screen.getByTestId("profile-select")).toBeInTheDocument();
    });
  });

  // SSH tab tests
  it("shows SSH fields when SSH tab is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-ssh"));

    expect(screen.getByTestId("ssh-host")).toBeInTheDocument();
    expect(screen.getByTestId("ssh-port")).toBeInTheDocument();
    expect(screen.getByTestId("ssh-username")).toBeInTheDocument();
    expect(screen.getByTestId("ssh-identity-file")).toBeInTheDocument();
  });

  it("Connect is disabled on SSH tab with empty host/username", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-ssh"));

    const connectBtn = screen.getByTestId("connect-btn");
    expect(connectBtn).toBeDisabled();
  });

  // Shell tab tests
  it("shows shell description when Shell tab is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-shell"));

    expect(screen.getByTestId("shell-tab-content")).toBeInTheDocument();
  });

  it("Connect is enabled on Shell tab", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-shell"));

    const connectBtn = screen.getByTestId("connect-btn");
    expect(connectBtn).not.toBeDisabled();
  });

  it("calls onConnect with shell type when Shell Connect is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-shell"));
    await user.click(screen.getByTestId("connect-btn"));

    expect(defaultProps.onConnect).toHaveBeenCalledWith(
      expect.objectContaining({ type: "shell" })
    );
  });

  it("hides Save as Profile button on SSH and Shell tabs", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-ssh"));
    expect(screen.queryByTestId("save-as-profile-btn")).not.toBeInTheDocument();

    await user.click(screen.getByTestId("tab-shell"));
    expect(screen.queryByTestId("save-as-profile-btn")).not.toBeInTheDocument();
  });

  // Modbus tab tests — the Modbus tab is not a real connection; its action opens
  // the dedicated panel. Regression guard for the bug where it fell through the
  // connect handler and silently created a Local Shell session.
  it("Modbus tab Connect opens the panel and does NOT create a shell", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    const onOpenModbus = vi.fn();
    render(<ConnectionDialog {...defaultProps} onOpenModbus={onOpenModbus} />);

    await user.click(screen.getByTestId("tab-modbus"));
    expect(screen.getByText("Open Modbus Panel")).toBeInTheDocument();

    await user.click(screen.getByTestId("connect-btn"));

    expect(onOpenModbus).toHaveBeenCalledTimes(1);
    expect(defaultProps.onClose).toHaveBeenCalled();
    expect(defaultProps.onConnect).not.toHaveBeenCalled();
  });

  it("hides Save as Profile button on the Modbus tab", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await user.click(screen.getByTestId("tab-modbus"));
    expect(screen.queryByTestId("save-as-profile-btn")).not.toBeInTheDocument();
  });

  // Default Serial Config (gh #115): new connections must pick up the persisted
  // default_* settings rather than the hardcoded 115200/8/1/none/none.
  it("pre-fills serial config from persisted default_* settings", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          default_baud: 9600,
          default_data_bits: 7,
          default_stop_bits: 2,
          default_parity: "even",
          default_flow_control: "rtscts",
        });
      }
      if (cmd === "list_ports") {
        return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      }
      return Promise.resolve([]);
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    // Wait for the seeded settings + auto-selected first port to land.
    await vi.waitFor(() => {
      expect(screen.getByTestId("connect-btn")).not.toBeDisabled();
      expect(screen.getByDisplayValue("9600")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("connect-btn"));

    expect(defaultProps.onConnect).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "serial",
        port: "/dev/ttyUSB0",
        baud: 9600,
        dataBits: 7,
        stopBits: 2,
        parity: "even",
        flowControl: "rtscts",
      })
    );
  });

  it("selecting a profile overrides the global default serial config", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          default_baud: 9600,
          default_data_bits: 7,
          default_stop_bits: 2,
          default_parity: "even",
          default_flow_control: "rtscts",
        });
      }
      if (cmd === "list_ports") {
        return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      }
      if (cmd === "profile_list") {
        return Promise.resolve([
          {
            id: "p1",
            name: "Arduino",
            port: "/dev/ttyUSB0",
            baud_rate: 57600,
            data_bits: 8,
            stop_bits: 1,
            parity: "none",
            flow_control: "none",
            last_used: null,
          },
        ]);
      }
      return Promise.resolve([]);
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);

    await vi.waitFor(() => {
      expect(screen.getByTestId("profile-select")).toBeInTheDocument();
    });

    await user.selectOptions(screen.getByTestId("profile-select"), "p1");
    await user.click(screen.getByTestId("connect-btn"));

    expect(defaultProps.onConnect).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "serial",
        baud: 57600,
        dataBits: 8,
        stopBits: 1,
        parity: "none",
        flowControl: "none",
      })
    );
  });
});
