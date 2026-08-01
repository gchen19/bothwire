import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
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
});
