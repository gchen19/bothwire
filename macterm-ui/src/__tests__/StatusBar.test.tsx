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
});
