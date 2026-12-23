import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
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

  /** Answer `get_settings` with the given serial defaults. */
  const settingsMock = (settings: Record<string, unknown>) =>
    (invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve(settings);
      if (cmd === "list_ports") return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      return Promise.resolve([]);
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

  // gh #356: Settings offered rates the dialog did not. The select then showed
  // its first option while the port opened at the real rate.
  it.each([4800, 250000])("shows a default rate of %i as it is", async (rate) => {
    settingsMock({ default_baud: rate });
    render(<ConnectionDialog {...defaultProps} />);
    await waitFor(() => expect(screen.getByTestId("serial-baud-select")).toHaveValue(String(rate)));
  });

  it("shows baud rate options", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Baud rate")).toBeInTheDocument();
    expect(screen.getByText("9600")).toBeInTheDocument();
    expect(screen.getByText("115200")).toBeInTheDocument();
    expect(screen.getByText("921600")).toBeInTheDocument();
  });

  // ── Fields, labels and the Advanced disclosure (gh #241, gh #272) ─────────
  //
  // Six always-visible dropdowns made Port and Baud — the two anyone actually
  // changes — the same visual weight as four that read 8-N-1-none for
  // essentially every device. And none of the six had a programmatic name.

  it("labels every serial control, and each label focuses its own field", () => {
    render(<ConnectionDialog {...defaultProps} />);
    // `getByLabelText` resolves through the accessibility tree, so it passes
    // only if the association is real — which is the whole of gh #272.
    for (const name of [
      "Port",
      "Baud rate",
      "Data bits",
      "Stop bits",
      "Parity",
      "Flow control",
    ]) {
      expect(screen.getByLabelText(name)).toBeInTheDocument();
    }
  });

  it("uses sentence case, not the uppercase eyebrows that read as headings", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Baud rate")).toBeInTheDocument();
    expect(screen.queryByText("Baud Rate")).toBeNull();
    expect(screen.getByText("Data bits")).toBeInTheDocument();
    expect(screen.getByText("Flow control")).toBeInTheDocument();
  });

  it("keeps framing behind Advanced, collapsed at 8-N-1", () => {
    render(<ConnectionDialog {...defaultProps} />);
    const advanced = screen.getByTestId("serial-advanced") as HTMLDetailsElement;
    expect(advanced.open).toBe(false);
    // Collapsed, not removed — the controls are still there to be opened.
    expect(within(advanced).getByLabelText("Parity")).toBeInTheDocument();
  });

  it("opens Advanced by itself when the framing is not the default", async () => {
    // A non-standard config must never be hidden from the person who set it.
    settingsMock({ default_parity: "even" });
    render(<ConnectionDialog {...defaultProps} />);
    await waitFor(() =>
      expect((screen.getByTestId("serial-advanced") as HTMLDetailsElement).open).toBe(true)
    );
  });

  it("keeps the port refresh button off the control line", () => {
    // Beside the control it stole width from that one input, so Port ended
    // 33px short of every field under it and the form had two right edges.
    render(<ConnectionDialog {...defaultProps} />);
    const refresh = screen.getByTestId("refresh-ports");
    expect(refresh.closest(".form-field-header")).not.toBeNull();
    // Same parent as the label, not a sibling of the select.
    expect(refresh.previousElementSibling?.tagName).toBe("LABEL");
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

  it("reveals Advanced when a loaded profile carries a non-default framing", async () => {
    // The acceptance criterion is that a non-standard config is never hidden
    // from the person who set it — including when it arrives via a profile
    // rather than from the global defaults.
    (invoke as ReturnType<typeof vi.fn>).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve({});
      if (cmd === "list_ports") return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      if (cmd === "profile_list")
        return Promise.resolve([
          {
            id: "p1",
            name: "Odd meter",
            port: "/dev/ttyUSB0",
            baud_rate: 9600,
            data_bits: 7,
            stop_bits: 2,
            parity: "odd",
            flow_control: "none",
            last_used: null,
          },
        ]);
      return Promise.resolve([]);
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);
    await waitFor(() => expect(screen.getByTestId("profile-select")).toBeInTheDocument());

    const advanced = screen.getByTestId("serial-advanced") as HTMLDetailsElement;
    expect(advanced.open).toBe(false);

    await user.selectOptions(screen.getByTestId("profile-select"), "p1");
    await waitFor(() => expect(advanced.open).toBe(true));
  });
});
