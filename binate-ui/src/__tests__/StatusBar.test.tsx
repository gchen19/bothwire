import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import StatusBar from "../components/StatusBar";

describe("StatusBar", () => {
  const defaultProps = {
    connected: false,
    portName: "",
    baudRate: 115200,
    txBytes: 0,
    rxBytes: 0,
  };

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders the status bar", () => {
    render(<StatusBar {...defaultProps} />);
    expect(screen.getByText("Disconnected")).toBeInTheDocument();
  });

  it("shows Connected when connected", () => {
    render(<StatusBar {...defaultProps} connected={true} portName="/dev/ttyUSB0" />);
    expect(screen.getByText("Connected")).toBeInTheDocument();
  });

  it("shows port name and baud when connected", () => {
    render(
      <StatusBar
        {...defaultProps}
        connected={true}
        portName="/dev/ttyUSB0"
        baudRate={9600}
      />
    );
    expect(screen.getByText("/dev/ttyUSB0 @ 9600")).toBeInTheDocument();
  });

  it("shows TX counter", () => {
    render(<StatusBar {...defaultProps} txBytes={1234} />);
    expect(screen.getByTestId("tx-counter")).toHaveTextContent("TX: 1.2K");
  });

  it("shows RX counter", () => {
    render(<StatusBar {...defaultProps} rxBytes={512} />);
    expect(screen.getByTestId("rx-counter")).toHaveTextContent("RX: 512");
  });

  it("shows modem signal labels", () => {
    render(<StatusBar {...defaultProps} />);
    expect(screen.getByText("CTS")).toBeInTheDocument();
    expect(screen.getByText("DSR")).toBeInTheDocument();
    expect(screen.getByText("DCD")).toBeInTheDocument();
  });

  // gh #179 — a dropped session must be legible at a glance, and must not take
  // the port name down with it.
  describe("disconnected state", () => {
    it("marks the indicator disconnected without relying on text alone", () => {
      render(<StatusBar {...defaultProps} portName="/dev/ttyUSB0" />);
      const indicator = screen.getByTestId("connection-indicator");
      expect(indicator).toHaveAttribute("data-connected", "false");
      expect(indicator).toHaveClass("disconnected");
      expect(indicator).not.toHaveClass("connected");
    });

    it("keeps showing which port dropped", () => {
      render(
        <StatusBar {...defaultProps} portName="/dev/ttyUSB0" baudRate={9600} />
      );
      const port = screen.getByText("/dev/ttyUSB0 @ 9600");
      expect(port).toBeInTheDocument();
      expect(port).toHaveClass("stale");
    });

    it("does not mark the port stale while connected", () => {
      render(
        <StatusBar
          {...defaultProps}
          connected={true}
          portName="/dev/ttyUSB0"
          baudRate={9600}
        />
      );
      expect(screen.getByText("/dev/ttyUSB0 @ 9600")).not.toHaveClass("stale");
      expect(screen.getByTestId("connection-indicator")).toHaveAttribute(
        "data-connected",
        "true"
      );
    });

    it("renders no port element when there is no port to name", () => {
      render(<StatusBar {...defaultProps} />);
      expect(screen.queryByText(/@/)).not.toBeInTheDocument();
    });
  });

  // gh #182
  describe("external-client badge", () => {
    it("is hidden when nothing is driving the session", () => {
      render(<StatusBar {...defaultProps} connected={true} portName="/dev/ttyUSB0" />);
      expect(screen.queryByTestId("status-driven")).not.toBeInTheDocument();
    });

    it("shows when a script / CLI / agent is attached", () => {
      render(
        <StatusBar {...defaultProps} connected={true} portName="/dev/ttyUSB0" driven={true} />
      );
      expect(screen.getByTestId("status-driven")).toBeInTheDocument();
    });
  });

  // gh #183
  describe("reconnecting state", () => {
    it("shows the attempt number while retrying", () => {
      render(<StatusBar {...defaultProps} portName="/dev/ttyUSB0" reconnectAttempt={3} />);
      expect(screen.getByText("Reconnecting… (#3)")).toBeInTheDocument();
      expect(screen.getByTestId("connection-indicator")).toHaveClass("reconnecting");
    });

    it("is distinct from plain disconnected", () => {
      render(<StatusBar {...defaultProps} portName="/dev/ttyUSB0" />);
      expect(screen.getByText("Disconnected")).toBeInTheDocument();
      expect(screen.getByTestId("connection-indicator")).toHaveClass("disconnected");
    });

    it("connected wins over a stale attempt count", () => {
      render(
        <StatusBar
          {...defaultProps}
          connected={true}
          portName="/dev/ttyUSB0"
          reconnectAttempt={2}
        />
      );
      expect(screen.getByText("Connected")).toBeInTheDocument();
    });
  });

  // gh #360 — a dropped port looked almost the same as a live one, and nothing
  // on screen could bring it back.
  describe("a dropped port", () => {
    const LOST = new Date(2026, 0, 2, 16, 24, 10).getTime();
    const BACK = new Date(2026, 0, 2, 16, 25, 2).getTime();
    const dropped = { ...defaultProps, sessionId: "s1", portName: "/dev/ttyUSB0" };

    const answer = (replies: Record<string, () => Promise<unknown>>) =>
      vi
        .mocked(invoke)
        .mockImplementation(((cmd: string) => (replies[cmd] ?? (() => Promise.resolve([])))()) as any);

    const emitStatus = (payload: Record<string, unknown>) =>
      act(() => {
        for (const [name, handler] of vi.mocked(listen).mock.calls) {
          if (name === "session-status") handler({ payload } as any);
        }
      });

    afterEach(() => {
      vi.mocked(invoke).mockReset().mockResolvedValue([]);
    });

    it("gives the bar its own look for each state", () => {
      const { rerender } = render(<StatusBar {...dropped} />);
      expect(screen.getByTestId("status-bar")).toHaveClass("disconnected");
      rerender(<StatusBar {...dropped} reconnectAttempt={2} />);
      expect(screen.getByTestId("status-bar")).toHaveClass("reconnecting");
      expect(screen.getByTestId("status-bar")).not.toHaveClass("disconnected");
      rerender(<StatusBar {...dropped} connected={true} />);
      expect(screen.getByTestId("status-bar")).toHaveClass("connected");
    });

    it("turns the modem lights off", async () => {
      answer({
        modem_status: () => Promise.resolve({ cts: true, dsr: true, dcd: true, ri: false }),
      });
      const { rerender } = render(<StatusBar {...dropped} connected={true} />);
      await waitFor(() => expect(screen.getByText("CTS")).toHaveClass("active"));
      rerender(<StatusBar {...dropped} connected={false} />);
      for (const name of ["CTS", "DSR", "DCD"]) {
        expect(screen.getByText(name)).not.toHaveClass("active");
      }
    });

    it("says when the port was lost, and when it returned", () => {
      render(<StatusBar {...dropped} />);
      expect(screen.queryByTestId("status-link-times")).not.toBeInTheDocument();
      emitStatus({ sessionId: "other", lost_at: LOST });
      expect(screen.queryByTestId("status-link-times")).not.toBeInTheDocument();
      emitStatus({ sessionId: "s1", lost_at: LOST, returned_at: null });
      expect(screen.getByTestId("status-link-times")).toHaveTextContent("Lost 16:24:10");
      emitStatus({ sessionId: "s1", lost_at: LOST, returned_at: BACK });
      expect(screen.getByTestId("status-link-times")).toHaveTextContent(
        "Lost 16:24:10, back 16:25:02"
      );
    });

    it("asks for the state of a session that dropped before it was selected", async () => {
      answer({ session_status: () => Promise.resolve({ lost_at: LOST, reconnect_attempt: 3 }) });
      render(<StatusBar {...dropped} />);
      expect(await screen.findByText("Lost 16:24:10")).toBeInTheDocument();
      expect(screen.getByText("Reconnecting… (#3)")).toBeInTheDocument();
      expect(invoke).toHaveBeenCalledWith("session_status", { sessionId: "s1" });
    });

    it("reconnects this session with one press, and says why if it can't", async () => {
      answer({ reconnect_session: () => Promise.reject("The device is not attached") });
      const { rerender } = render(<StatusBar {...dropped} />);
      await userEvent.click(screen.getByRole("button", { name: "Reconnect" }));
      expect(invoke).toHaveBeenCalledWith("reconnect_session", { sessionId: "s1" });
      expect(await screen.findByRole("alert")).toHaveTextContent("The device is not attached");

      // Neither the button nor the old error has any business on a live port.
      rerender(<StatusBar {...dropped} connected={true} />);
      expect(screen.queryByRole("button")).not.toBeInTheDocument();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });

    it("forgets why a press failed once the port has been back", async () => {
      answer({ reconnect_session: () => Promise.reject("The device is not attached") });
      const { rerender } = render(<StatusBar {...dropped} />);
      await userEvent.click(screen.getByRole("button", { name: "Reconnect" }));
      expect(await screen.findByRole("alert")).toBeInTheDocument();

      // Auto-reconnect brings it back, and later it drops again.
      emitStatus({ sessionId: "s1", connected: true, lost_at: LOST, returned_at: BACK });
      rerender(<StatusBar {...dropped} connected={true} />);
      emitStatus({ sessionId: "s1", connected: false, lost_at: BACK });
      rerender(<StatusBar {...dropped} connected={false} />);
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });

    it("offers no Reconnect for a shell that has exited", () => {
      render(<StatusBar {...dropped} sessionType="shell" />);
      expect(screen.queryByRole("button")).not.toBeInTheDocument();
    });
  });
});
