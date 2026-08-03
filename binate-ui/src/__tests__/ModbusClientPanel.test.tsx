import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import ModbusClientPanel from "../components/ModbusClientPanel";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// ---------------------------------------------------------------------------
// Event bus mock — captures the `listen()` callbacks so tests can simulate
// backend-emitted events by calling `emitEvent()`.
// ---------------------------------------------------------------------------

type EventCallback = (event: { payload: unknown }) => void;
const eventCallbacks = new Map<string, EventCallback>();

vi.mocked(listen).mockImplementation(async (name, cb) => {
  eventCallbacks.set(name, cb as EventCallback);
  return () => {
    eventCallbacks.delete(name);
  };
});

function emitEvent(name: string, payload: unknown) {
  const cb = eventCallbacks.get(name);
  if (cb) cb({ payload });
}

// ---------------------------------------------------------------------------
// Invoke mock — most tests override this per-test. Takes a handler that
// maps (cmd, args) → response. Returning `undefined` means "not stubbed,
// resolve to null" so the component's error paths stay quiet.
// ---------------------------------------------------------------------------

function setInvokeMock(
  handler: (cmd: string, args?: Record<string, unknown>) => unknown,
) {
  vi.mocked(invoke).mockImplementation((cmd, args) => {
    const out = handler(cmd, args as Record<string, unknown> | undefined);
    return Promise.resolve(out ?? null);
  });
}

const SEED_SESSION = {
  id: "sess-1",
  name: "Test session",
  config: {
    transportType: "tcp",
    serialPort: "",
    serialConfig: {
      baud_rate: 115200,
      data_bits: 8,
      stop_bits: 1,
      parity: "none",
      flow_control: "none",
    },
    tcpHost: "127.0.0.1",
    tcpPort: 502,
    unitId: 1,
    timeoutMs: 1000,
    retries: 0,
  },
  connected: true,
  polling: false,
};

function invokeForActiveSession(session = SEED_SESSION) {
  return (cmd: string) => {
    switch (cmd) {
      case "modbus_sessions_list":
        return [session];
      case "list_ports":
      case "modbus_frame_log":
        return [];
      default:
        return null;
    }
  };
}

describe("ModbusClientPanel", () => {
  beforeEach(() => {
    eventCallbacks.clear();
    vi.clearAllMocks();
  });

  it("renders nothing when visible is false", () => {
    setInvokeMock(() => []);
    const { container } = render(<ModbusClientPanel visible={false} />);
    expect(
      container.querySelector('[data-testid="modbus-panel"]'),
    ).toBeNull();
  });

  it("renders connection form with serial defaults when visible", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);

    expect(await screen.findByText("New Connection")).toBeInTheDocument();
    // Mode toggle is present with Client selected by default.
    expect(screen.getByRole("tab", { name: "Client" })).toBeInTheDocument();
    expect(
      screen.getByRole("tab", { name: "Server / Simulator" }),
    ).toBeInTheDocument();
    // Default transport is serialRtu → Port/Baud/Parity fields, no Host input.
    expect(screen.getByText("Port")).toBeInTheDocument();
    expect(screen.getByText("Baud")).toBeInTheDocument();
    expect(screen.getByText("Parity")).toBeInTheDocument();
    expect(screen.queryByPlaceholderText("192.168.1.10")).toBeNull();
  });

  it("switches form fields when transport changes to Modbus TCP", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    const transportSelect = screen.getByLabelText(/Transport/);
    fireEvent.change(transportSelect, { target: { value: "tcp" } });

    expect(screen.getByText("Host")).toBeInTheDocument();
    expect(screen.getByPlaceholderText("192.168.1.10")).toBeInTheDocument();
    // Serial-only fields are now gone.
    expect(screen.queryByText("Baud")).toBeNull();
  });

  it("disables Connect until TCP host is provided, enables once filled", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcp" },
    });

    const connectBtn = screen.getByRole("button", { name: /Connect/ });
    expect(connectBtn).toBeDisabled();

    fireEvent.change(screen.getByPlaceholderText("192.168.1.10"), {
      target: { value: "10.0.0.5" },
    });
    expect(connectBtn).not.toBeDisabled();
  });

  it("calls modbus_connect with the configured settings", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "modbus_sessions_list") return Promise.resolve([]);
      if (cmd === "list_ports") return Promise.resolve([]);
      if (cmd === "modbus_connect") return Promise.resolve("sess-42");
      return Promise.resolve(null);
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcp" },
    });
    fireEvent.change(screen.getByPlaceholderText("192.168.1.10"), {
      target: { value: "192.168.1.42" },
    });

    fireEvent.click(screen.getByRole("button", { name: /Connect/ }));

    await vi.waitFor(() => {
      const connectCall = calls.find((c) => c.cmd === "modbus_connect");
      expect(connectCall).toBeDefined();
      const args = connectCall!.args as {
        config: { tcpHost: string; transportType: string };
        name: string | null;
      };
      expect(args.config.transportType).toBe("tcp");
      expect(args.config.tcpHost).toBe("192.168.1.42");
      expect(args.name).toBeNull();
    });
  });

  it("offers Serial ASCII as a selectable (not disabled) transport", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    const asciiOption = screen.getByRole("option", {
      name: "Serial ASCII",
    }) as HTMLOptionElement;
    expect(asciiOption).toBeInTheDocument();
    expect(asciiOption.disabled).toBe(false);
  });

  it("renders the serial config form and connects with transportType serialAscii", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "modbus_sessions_list") return Promise.resolve([]);
      if (cmd === "list_ports") {
        return Promise.resolve([{ path: "/dev/ttyUSB0", description: "FTDI" }]);
      }
      if (cmd === "modbus_connect") return Promise.resolve("sess-ascii");
      return Promise.resolve(null);
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "serialAscii" },
    });

    // Same serial fields as Serial RTU appear (port + serial params).
    expect(screen.getByText("Baud")).toBeInTheDocument();
    expect(screen.getByText("Parity")).toBeInTheDocument();
    expect(screen.queryByPlaceholderText("192.168.1.10")).toBeNull();

    // Connect stays disabled until a port is chosen, then enables.
    const connectBtn = screen.getByRole("button", { name: /Connect/ });
    expect(connectBtn).toBeDisabled();
    // The <option> comes from `refreshPorts()`, a different promise from
    // anything awaited above — "New Connection" renders on the very first pass,
    // before any invoke settles, so it gates nothing (gh #184, same shape as
    // #197). Selecting a value with no matching <option> silently leaves the
    // select at "", and the enabled-button assertion below fails.
    const portSelect = screen.getByTestId("modbus-serial-port-select");
    await within(portSelect).findByRole("option", { name: /\/dev\/ttyUSB0/ });
    fireEvent.change(portSelect, {
      target: { value: "/dev/ttyUSB0" },
    });
    expect(connectBtn).not.toBeDisabled();

    fireEvent.click(connectBtn);

    await vi.waitFor(() => {
      const connectCall = calls.find((c) => c.cmd === "modbus_connect");
      expect(connectCall).toBeDefined();
      const args = connectCall!.args as {
        config: { transportType: string; serialPort: string };
        name: string | null;
      };
      expect(args.config.transportType).toBe("serialAscii");
      expect(args.config.serialPort).toBe("/dev/ttyUSB0");
      expect(args.name).toBeNull();
    });
  });

  it("shows Request form and Raw Frame Log when a session is active", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);

    expect(await screen.findByText("Request")).toBeInTheDocument();
    expect(screen.getByText("Raw Frame Log")).toBeInTheDocument();
    expect(screen.getByText("No frames yet.")).toBeInTheDocument();
    // New Connection form should be gone now.
    expect(screen.queryByText("New Connection")).toBeNull();
  });

  it("renders the annotated frame-field breakdown only when toggled on", async () => {
    const frame = {
      timestamp: 1000,
      direction: "tx",
      raw_bytes: [1, 3, 0, 0, 0, 2, 0xc4, 0x0b],
      summary: "FC03 Read Holding Registers",
      fields: [
        { name: "Unit", value: "1" },
        { name: "Function", value: "0x03" },
        { name: "CRC", value: "0x0BC4" },
      ],
      color: "cyan",
    };
    setInvokeMock((cmd: string) => {
      switch (cmd) {
        case "modbus_sessions_list":
          return [SEED_SESSION];
        case "modbus_frame_log":
          return [frame];
        default:
          return null;
      }
    });
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ModbusClientPanel visible={true} />);

    // The summary line always renders once the frame log loads.
    expect(
      await screen.findByText("FC03 Read Holding Registers"),
    ).toBeInTheDocument();
    // Field values are hidden by default (the CRC value is unique to the
    // breakdown — the raw-bytes span shows "C4 0B", not "0x0BC4").
    expect(screen.queryByText("0x0BC4")).toBeNull();

    await user.click(screen.getByTitle("Toggle field details"));

    expect(await screen.findByText("0x0BC4")).toBeInTheDocument();
  });

  it("renders registers when a modbus-data-changed event fires for the active session", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    emitEvent("modbus-data-changed", {
      sessionId: "sess-1",
      registers: [
        { address: 100, raw_value: 0x1234, timestamp: Date.now() },
        { address: 101, raw_value: 0x00FF, timestamp: Date.now() },
      ],
      coils: [],
    });

    // Table header appears once data is present.
    const heading = await screen.findByText(/Registers \(2\)/);
    const section = heading.closest(".modbus-section") as HTMLElement;
    expect(section).toBeTruthy();
    const rows = within(section).getAllByRole("row");
    // Header + 2 data rows.
    expect(rows.length).toBe(3);
    // Default dataType=uint16, default addressBase=zero → "100" / "101".
    expect(within(section).getByText("100")).toBeInTheDocument();
    expect(within(section).getByText("101")).toBeInTheDocument();
    // Raw column shows zero-padded hex.
    expect(within(section).getByText(/0x1234/)).toBeInTheDocument();
    // Value column: uint16 decimal → 0x1234 = 4660, 0x00FF = 255.
    expect(within(section).getByText("4660")).toBeInTheDocument();
    expect(within(section).getByText("255")).toBeInTheDocument();
  });

  it("ignores modbus-data-changed for a different session id", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    emitEvent("modbus-data-changed", {
      sessionId: "sess-OTHER",
      registers: [
        { address: 999, raw_value: 0xBEEF, timestamp: Date.now() },
      ],
      coils: [],
    });

    // Allow any pending updates to flush before asserting absence.
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText(/Registers \(/)).toBeNull();
    expect(screen.queryByText(/0xBEEF/)).toBeNull();
  });

  it("surfaces modbus-poll-error event messages for the active session", async () => {
    setInvokeMock(invokeForActiveSession({ ...SEED_SESSION, polling: true }));
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    emitEvent("modbus-poll-error", {
      sessionId: "sess-1",
      error: "Response timeout",
    });

    expect(await screen.findByText("Response timeout")).toBeInTheDocument();
  });

  it("ignores modbus-poll-error for a different session id", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    emitEvent("modbus-poll-error", {
      sessionId: "sess-other",
      error: "Should not appear",
    });

    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText("Should not appear")).toBeNull();
  });

  it("calls modbus_disconnect when the session disconnect button is clicked", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([SEED_SESSION]);
        case "list_ports":
        case "modbus_frame_log":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    // The session-bar disconnect button has title "Disconnect this session".
    fireEvent.click(
      screen.getByRole("button", { name: /Disconnect this session/ }),
    );

    await vi.waitFor(() => {
      const disc = calls.find((c) => c.cmd === "modbus_disconnect");
      expect(disc).toBeDefined();
      expect(
        (disc!.args as { sessionId: string }).sessionId,
      ).toBe("sess-1");
    });
  });

  it("clamps register address input to 0–65535 via HTML min/max attributes", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    // The Start Address input is inside the Request section.
    const addrInputs = screen.getAllByLabelText(/Start|Address/i);
    // First labelled "Start Address" is the one we want (others are label/form inputs inside the request form).
    const startAddr = addrInputs.find(
      (el) =>
        el instanceof HTMLInputElement &&
        el.getAttribute("type") === "number" &&
        el.getAttribute("max") === "65535",
    ) as HTMLInputElement | undefined;
    expect(startAddr).toBeDefined();
    expect(startAddr!.min).toBe("0");
    expect(startAddr!.max).toBe("65535");
  });

  // -------------------------------------------------------------------------
  // Server / Simulator mode
  // -------------------------------------------------------------------------

  const RUNNING_SERVER: {
    id: string;
    name: string;
    bindAddress: string;
    connectionCount: number;
    requestCount: number;
    running: boolean;
  } = {
    id: "srv-1",
    name: "Modbus Server @ 127.0.0.1:5020",
    bindAddress: "127.0.0.1:5020",
    connectionCount: 0,
    requestCount: 0,
    running: true,
  };

  it("shows the Start Simulator form when switching to Server mode", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      if (cmd === "modbus_server_status") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    fireEvent.click(screen.getByRole("tab", { name: "Server / Simulator" }));

    expect(await screen.findByText("Start Simulator")).toBeInTheDocument();
    expect(screen.getByText("Bind Host")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /Start Server/ }),
    ).toBeInTheDocument();
    // Client request form should not be present in server mode.
    expect(screen.queryByText("New Connection")).toBeNull();
  });

  it("calls modbus_server_start with the configured bind settings", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
        case "list_ports":
        case "modbus_server_status":
          return Promise.resolve([]);
        case "modbus_server_start":
          return Promise.resolve(RUNNING_SERVER);
        case "modbus_server_get_registers":
          return Promise.resolve([0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");
    fireEvent.click(screen.getByRole("tab", { name: "Server / Simulator" }));
    await screen.findByText("Start Simulator");

    fireEvent.click(screen.getByRole("button", { name: /Start Server/ }));

    await vi.waitFor(() => {
      const startCall = calls.find((c) => c.cmd === "modbus_server_start");
      expect(startCall).toBeDefined();
      const cfg = (startCall!.args as { config: ModbusServerConfigShape })
        .config;
      expect(cfg.bindHost).toBe("127.0.0.1");
      expect(cfg.bindPort).toBe(502);
    });

    // Once running, status + data table editor appear.
    expect(await screen.findByText("Simulator Running")).toBeInTheDocument();
    expect(screen.getByText("Data Table")).toBeInTheDocument();
    expect(screen.getByText(/127\.0\.0\.1:5020/)).toBeInTheDocument();
  });

  it("applies edited register values via modbus_server_set_registers", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
        case "list_ports":
          return Promise.resolve([]);
        case "modbus_server_status":
          return Promise.resolve([RUNNING_SERVER]);
        case "modbus_server_start":
          return Promise.resolve(RUNNING_SERVER);
        case "modbus_server_get_registers":
          return Promise.resolve([0, 0, 0]);
        case "modbus_server_frame_log":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");
    fireEvent.click(screen.getByRole("tab", { name: "Server / Simulator" }));

    // Server is already running (status returns it) → editor shows up.
    const heading = await screen.findByText("Data Table");
    const section = heading.closest(".modbus-section") as HTMLElement;
    // Edit the first register cell. The heading renders as soon as the server
    // is known, but the cells come from `modbus_server_get_registers`, which
    // resolves a tick later — so wait for the inputs rather than the section
    // (gh #197). A synchronous getAllByRole here passed only when the mocked
    // promise happened to settle in the same flush as the heading.
    const cellInputs = await within(section).findAllByRole("textbox");
    fireEvent.change(cellInputs[0], { target: { value: "0x00FF" } });

    fireEvent.click(within(section).getByRole("button", { name: "Apply" }));

    await vi.waitFor(() => {
      const setCall = calls.find((c) => c.cmd === "modbus_server_set_registers");
      expect(setCall).toBeDefined();
      const args = setCall!.args as {
        serverId: string;
        kind: string;
        startAddress: number;
        values: number[];
      };
      expect(args.serverId).toBe("srv-1");
      expect(args.kind).toBe("holding");
      expect(args.values[0]).toBe(0x00ff);
    });
  });

  // -------------------------------------------------------------------------
  // Device profiles
  // -------------------------------------------------------------------------

  const SEED_PROFILE = {
    id: "prof-1",
    name: "Gateway A",
    transportType: "tcp",
    serialPort: "",
    serialConfig: {
      baud_rate: 19200,
      data_bits: 8,
      stop_bits: 1,
      parity: "even",
      flow_control: "none",
    },
    tcpHost: "10.0.0.9",
    tcpPort: 1502,
    unitId: 7,
    timeoutMs: 1500,
    retries: 2,
    pollIntervalMs: 750,
    registers: [],
    lastUsed: null,
  };

  it("lists saved device profiles on the connection screen", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_profiles_list") return [SEED_PROFILE];
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);

    expect(await screen.findByText("Device Profiles")).toBeInTheDocument();
    expect(await screen.findByText("Gateway A")).toBeInTheDocument();
    // Summary shows the TCP host:port and unit id.
    expect(screen.getByText(/TCP 10\.0\.0\.9:1502/)).toBeInTheDocument();
  });

  it("saves the current connection config via modbus_profile_save", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") {
        return Promise.resolve([]);
      }
      if (cmd === "modbus_profiles_list") return Promise.resolve([]);
      return Promise.resolve(null);
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Device Profiles");

    // Configure a TCP connection in the form.
    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcp" },
    });
    fireEvent.change(screen.getByPlaceholderText("192.168.1.10"), {
      target: { value: "172.16.0.1" },
    });

    // Open the save form, name it, confirm.
    await user.click(screen.getByTestId("modbus-save-profile-toggle"));
    fireEvent.change(screen.getByTestId("modbus-profile-name-input"), {
      target: { value: "My PLC" },
    });
    await user.click(screen.getByTestId("modbus-save-profile-confirm"));

    await vi.waitFor(() => {
      const saveCall = calls.find((c) => c.cmd === "modbus_profile_save");
      expect(saveCall).toBeDefined();
      const profile = (saveCall!.args as { profile: Record<string, unknown> })
        .profile;
      expect(profile.name).toBe("My PLC");
      expect(profile.transportType).toBe("tcp");
      expect(profile.tcpHost).toBe("172.16.0.1");
      // Connection fields are flattened at the top level (serde flatten).
      expect(profile.unitId).toBe(1);
      expect(typeof profile.id).toBe("string");
      expect(Array.isArray(profile.registers)).toBe(true);
    });
  });

  it("loads a profile into the connection form", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_profiles_list") return [SEED_PROFILE];
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Gateway A");

    await user.click(screen.getByTestId("modbus-load-profile-btn"));

    // Form should now reflect the profile: TCP transport with its host:port.
    const host = (await screen.findByPlaceholderText(
      "192.168.1.10",
    )) as HTMLInputElement;
    expect(host.value).toBe("10.0.0.9");
  });

  it("connects with a profile and marks it used", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_profiles_list":
          return Promise.resolve([SEED_PROFILE]);
        case "modbus_sessions_list":
        case "list_ports":
        case "modbus_frame_log":
          return Promise.resolve([]);
        case "modbus_connect":
          return Promise.resolve("sess-from-profile");
        default:
          return Promise.resolve(null);
      }
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Gateway A");

    await user.click(screen.getByTestId("modbus-connect-profile-btn"));

    await vi.waitFor(() => {
      const connectCall = calls.find((c) => c.cmd === "modbus_connect");
      expect(connectCall).toBeDefined();
      const args = connectCall!.args as {
        config: { tcpHost: string; unitId: number };
        name: string | null;
      };
      expect(args.config.tcpHost).toBe("10.0.0.9");
      expect(args.config.unitId).toBe(7);
      expect(args.name).toBe("Gateway A");

      const markCall = calls.find((c) => c.cmd === "modbus_profile_mark_used");
      expect(markCall).toBeDefined();
      expect((markCall!.args as { id: string }).id).toBe("prof-1");
    });
  });

  it("deletes a profile via modbus_profile_delete after confirmation", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "modbus_profiles_list") return Promise.resolve([SEED_PROFILE]);
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") {
        return Promise.resolve([]);
      }
      return Promise.resolve(null);
    });

    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Gateway A");

    // First click reveals the inline confirm; the confirm "Yes" triggers delete.
    await user.click(screen.getByTestId("modbus-delete-profile-btn"));
    await user.click(screen.getByTestId("modbus-confirm-delete-profile-btn"));

    await vi.waitFor(() => {
      const delCall = calls.find((c) => c.cmd === "modbus_profile_delete");
      expect(delCall).toBeDefined();
      expect((delCall!.args as { id: string }).id).toBe("prof-1");
    });
  });

  it("stops the server via modbus_server_stop", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
        case "list_ports":
          return Promise.resolve([]);
        case "modbus_server_status":
          return Promise.resolve([RUNNING_SERVER]);
        case "modbus_server_get_registers":
          return Promise.resolve([0, 0, 0]);
        case "modbus_server_frame_log":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");
    fireEvent.click(screen.getByRole("tab", { name: "Server / Simulator" }));
    await screen.findByText("Simulator Running");

    fireEvent.click(screen.getByRole("button", { name: /Stop server/ }));

    await vi.waitFor(() => {
      const stopCall = calls.find((c) => c.cmd === "modbus_server_stop");
      expect(stopCall).toBeDefined();
      expect((stopCall!.args as { serverId: string }).serverId).toBe("srv-1");
    });
  });

  // -------------------------------------------------------------------------
  // Extra function codes (FC0F / FC10 / FC07) + TcpTunnel transport
  // -------------------------------------------------------------------------

  it("offers TCP Tunnel as a transport and shows host/port fields", async () => {
    setInvokeMock((cmd) => {
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") return [];
      return null;
    });
    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    const tunnelOption = screen.getByRole("option", {
      name: /TCP Tunnel/,
    }) as HTMLOptionElement;
    expect(tunnelOption).toBeInTheDocument();
    expect(tunnelOption.disabled).toBe(false);

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcpTunnel" },
    });
    // Same host/port fields as TCP appear; serial-only fields are gone.
    expect(screen.getByText("Host")).toBeInTheDocument();
    expect(screen.getByPlaceholderText("192.168.1.10")).toBeInTheDocument();
    expect(screen.queryByText("Baud")).toBeNull();
  });

  it("connects with transportType tcpTunnel once a host is filled", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") {
        return Promise.resolve([]);
      }
      if (cmd === "modbus_connect") return Promise.resolve("sess-tunnel");
      return Promise.resolve(null);
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("New Connection");

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcpTunnel" },
    });
    const connectBtn = screen.getByRole("button", { name: /Connect/ });
    expect(connectBtn).toBeDisabled();

    fireEvent.change(screen.getByPlaceholderText("192.168.1.10"), {
      target: { value: "10.0.0.77" },
    });
    expect(connectBtn).not.toBeDisabled();
    fireEvent.click(connectBtn);

    await vi.waitFor(() => {
      const connectCall = calls.find((c) => c.cmd === "modbus_connect");
      expect(connectCall).toBeDefined();
      const args = connectCall!.args as {
        config: { transportType: string; tcpHost: string };
      };
      expect(args.config.transportType).toBe("tcpTunnel");
      expect(args.config.tcpHost).toBe("10.0.0.77");
    });
  });

  it("writes multiple registers (FC10) with a parsed value list", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([SEED_SESSION]);
        case "list_ports":
        case "modbus_frame_log":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    fireEvent.change(screen.getByLabelText(/Function/), {
      target: { value: "16" }, // 0x10
    });
    fireEvent.change(screen.getByTestId("modbus-write-values"), {
      target: { value: "1, 2, 0x00FF" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Write" }));

    await vi.waitFor(() => {
      const writeCall = calls.find(
        (c) => c.cmd === "modbus_write_multiple_registers",
      );
      expect(writeCall).toBeDefined();
      const args = writeCall!.args as {
        sessionId: string;
        unitId: number;
        startAddress: number;
        values: number[];
      };
      expect(args.sessionId).toBe("sess-1");
      expect(args.values).toEqual([1, 2, 0x00ff]);
    });
  });

  it("writes multiple coils (FC0F) with a parsed bit list", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([SEED_SESSION]);
        case "list_ports":
        case "modbus_frame_log":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    fireEvent.change(screen.getByLabelText(/Function/), {
      target: { value: "15" }, // 0x0F
    });
    fireEvent.change(screen.getByTestId("modbus-write-values"), {
      target: { value: "1, 0, on, off, true" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Write" }));

    await vi.waitFor(() => {
      const writeCall = calls.find(
        (c) => c.cmd === "modbus_write_multiple_coils",
      );
      expect(writeCall).toBeDefined();
      const args = writeCall!.args as {
        startAddress: number;
        values: boolean[];
      };
      expect(args.values).toEqual([true, false, true, false, true]);
    });
  });

  it("reads exception status (FC07) and renders the returned byte", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([SEED_SESSION]);
        case "list_ports":
        case "modbus_frame_log":
          return Promise.resolve([]);
        case "modbus_read_exception_status":
          return Promise.resolve(0xa5);
        default:
          return Promise.resolve(null);
      }
    });

    render(<ModbusClientPanel visible={true} />);
    await screen.findByText("Request");

    fireEvent.change(screen.getByLabelText(/Function/), {
      target: { value: "7" }, // 0x07
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Read Exception Status" }),
    );

    await vi.waitFor(() => {
      const call = calls.find(
        (c) => c.cmd === "modbus_read_exception_status",
      );
      expect(call).toBeDefined();
      expect((call!.args as { sessionId: string }).sessionId).toBe("sess-1");
    });

    const result = await screen.findByTestId("modbus-exception-status");
    expect(result.textContent).toContain("0xA5");
    expect(result.textContent).toContain("0b10100101");
  });
});

interface ModbusServerConfigShape {
  bindHost: string;
  bindPort: number;
}

// ===========================================================================
// Modbus connections as first-class sessions (gh #191)
//
// The panel is no longer a global takeover keyed off a boolean — it is the
// content view for a selected Modbus session, scoped by `selectedId` /
// `selectedKind` and reporting back through `onSessionsChanged`.
// ===========================================================================

describe("ModbusClientPanel — session scoping (gh #191)", () => {
  const SESSION_A = { ...SEED_SESSION, id: "sess-a", name: "PLC A" };
  const SESSION_B = { ...SEED_SESSION, id: "sess-b", name: "PLC B" };

  beforeEach(() => {
    eventCallbacks.clear();
    vi.clearAllMocks();
  });

  it("scopes to the session selected in the sidebar, not the first one", async () => {
    setInvokeMock((cmd) => {
      switch (cmd) {
        case "modbus_sessions_list":
          return [SESSION_A, SESSION_B];
        case "list_ports":
        case "modbus_frame_log":
          return [];
        default:
          return null;
      }
    });

    const { container } = render(
      <ModbusClientPanel visible={true} selectedId="sess-b" selectedKind="client" />,
    );
    await screen.findByText("Request");

    await vi.waitFor(() => {
      const select = container.querySelector(
        ".modbus-session-select",
      ) as HTMLSelectElement;
      expect(select.value).toBe("sess-b");
    });
  });

  it("sends requests to the selected session id", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      switch (cmd) {
        case "modbus_sessions_list":
          return Promise.resolve([SESSION_A, SESSION_B]);
        case "list_ports":
        case "modbus_frame_log":
        case "modbus_read_holding_registers":
          return Promise.resolve([]);
        default:
          return Promise.resolve(null);
      }
    });

    render(
      <ModbusClientPanel visible={true} selectedId="sess-b" selectedKind="client" />,
    );
    await screen.findByText("Request");

    fireEvent.click(screen.getByRole("button", { name: "Read" }));

    await vi.waitFor(() => {
      const call = calls.find((c) => c.cmd === "modbus_read_holding_registers");
      expect(call).toBeDefined();
      expect((call!.args as { sessionId: string }).sessionId).toBe("sess-b");
    });
  });

  it("switches to Server mode when a modbus-server session is selected", async () => {
    setInvokeMock((cmd) => {
      switch (cmd) {
        case "modbus_sessions_list":
        case "list_ports":
          return [];
        case "modbus_server_status":
          return [
            {
              id: "srv-1",
              name: "Simulator",
              bindAddress: "127.0.0.1:5020",
              connectionCount: 0,
              requestCount: 0,
              running: true,
            },
          ];
        case "modbus_server_get_registers":
        case "modbus_server_frame_log":
          return [];
        default:
          return null;
      }
    });

    render(
      <ModbusClientPanel visible={true} selectedId="srv-1" selectedKind="server" />,
    );

    await vi.waitFor(() => {
      expect(screen.getByRole("tab", { name: "Server / Simulator" })).toHaveAttribute(
        "aria-selected",
        "true",
      );
    });
  });

  it("notifies the host after connecting so the sidebar picks up the session", async () => {
    const onSessionsChanged = vi.fn();
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "modbus_sessions_list") return Promise.resolve([]);
      if (cmd === "list_ports") return Promise.resolve([]);
      if (cmd === "modbus_connect") return Promise.resolve("sess-42");
      return Promise.resolve(null);
    });

    render(
      <ModbusClientPanel visible={true} onSessionsChanged={onSessionsChanged} />,
    );
    await screen.findByText("New Connection");

    fireEvent.change(screen.getByLabelText(/Transport/), {
      target: { value: "tcp" },
    });
    fireEvent.change(screen.getByPlaceholderText("192.168.1.10"), {
      target: { value: "10.0.0.5" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Connect/ }));

    await vi.waitFor(() => expect(onSessionsChanged).toHaveBeenCalled());
  });

  it("notifies the host after disconnecting", async () => {
    const onSessionsChanged = vi.fn();
    setInvokeMock(invokeForActiveSession(SESSION_A));

    render(
      <ModbusClientPanel
        visible={true}
        selectedId="sess-a"
        selectedKind="client"
        onSessionsChanged={onSessionsChanged}
      />,
    );
    await screen.findByText("Request");

    fireEvent.click(screen.getByTitle("Disconnect this session"));
    await vi.waitFor(() => expect(onSessionsChanged).toHaveBeenCalled());
  });

  it("re-reads the session lists when refreshSignal is bumped", async () => {
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "modbus_sessions_list" || cmd === "list_ports") {
        return Promise.resolve([]);
      }
      return Promise.resolve(null);
    });

    const { rerender } = render(<ModbusClientPanel visible={true} refreshSignal={0} />);
    await screen.findByText("New Connection");
    const before = calls.filter((c) => c === "modbus_sessions_list").length;

    rerender(<ModbusClientPanel visible={true} refreshSignal={1} />);

    await vi.waitFor(() => {
      const after = calls.filter((c) => c === "modbus_sessions_list").length;
      expect(after).toBeGreaterThan(before);
    });
  });
});

describe("ModbusClientPanel — new-connection mode (gh #191)", () => {
  beforeEach(() => {
    eventCallbacks.clear();
    vi.clearAllMocks();
  });

  it("shows the connect form even when other Modbus sessions are open", async () => {
    setInvokeMock((cmd) => {
      switch (cmd) {
        case "modbus_sessions_list":
          return [SEED_SESSION];
        case "list_ports":
        case "modbus_frame_log":
          return [];
        default:
          return null;
      }
    });

    render(<ModbusClientPanel visible={true} newConnection={true} />);
    expect(await screen.findByText("New Connection")).toBeInTheDocument();
  });

  it("still auto-adopts the only session when not in new-connection mode", async () => {
    setInvokeMock(invokeForActiveSession());
    render(<ModbusClientPanel visible={true} />);
    expect(await screen.findByText("Request")).toBeInTheDocument();
    expect(screen.queryByText("New Connection")).toBeNull();
  });
});
