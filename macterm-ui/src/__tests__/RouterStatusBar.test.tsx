import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import RouterStatusBar from "../components/RouterStatusBar";
import type { RouterStatusData } from "../components/RouterStatusBar";

const baseStatus: RouterStatusData = {
  state: "Running",
  bytes_a_to_b: 1234,
  bytes_b_to_a: 5678,
  port_a: "/dev/ttyUSB0",
  port_b: "/dev/ttyUSB1",
  entry_count: 42,
  config_a: {
    baud_rate: 115200,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
  },
  config_b: {
    baud_rate: 9600,
    data_bits: 8,
    stop_bits: 1,
    parity: "even",
    flow_control: "rtscts",
  },
  modem_a: { cts: true, dsr: false, dcd: false, ri: false },
  modem_b: { cts: false, dsr: true, dcd: false, ri: false },
  bytes_sent_a: 100,
  bytes_received_a: 200,
  bytes_sent_b: 300,
  bytes_received_b: 400,
  connected_a: true,
  connected_b: true,
};

describe("RouterStatusBar", () => {
  it("renders the 3-row status bar", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("router-status-bar")).toBeInTheDocument();
    expect(screen.getByTestId("port-status-a")).toBeInTheDocument();
    expect(screen.getByTestId("port-status-b")).toBeInTheDocument();
    expect(screen.getByTestId("route-status-row")).toBeInTheDocument();
  });

  it("shows port names", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("port-status-a")).toHaveTextContent("ttyUSB0");
    expect(screen.getByTestId("port-status-b")).toHaveTextContent("ttyUSB1");
  });

  it("shows comma-formatted baud rates", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("port-status-a")).toHaveTextContent("115,200");
    expect(screen.getByTestId("port-status-b")).toHaveTextContent("9,600");
  });

  it("shows serial params", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("port-status-a")).toHaveTextContent("8N1");
    expect(screen.getByTestId("port-status-b")).toHaveTextContent("8E1");
  });

  it("shows modem LEDs", () => {
    render(<RouterStatusBar status={baseStatus} />);
    const allCts = screen.getAllByTestId("modem-cts");
    const allDsr = screen.getAllByTestId("modem-dsr");
    // Two ports, each with CTS and DSR
    expect(allCts.length).toBe(2);
    expect(allDsr.length).toBe(2);
  });

  it("shows route state label", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("route-status-row")).toHaveTextContent("Running");
  });

  it("shows byte counters", () => {
    render(<RouterStatusBar status={baseStatus} />);
    const row = screen.getByTestId("route-status-row");
    expect(row).toHaveTextContent("A→B:");
    expect(row).toHaveTextContent("B→A:");
  });

  it("shows entry count", () => {
    render(<RouterStatusBar status={baseStatus} />);
    expect(screen.getByTestId("route-status-row")).toHaveTextContent("42 entries");
  });

  it("handles idle state with no config", () => {
    const idleStatus: RouterStatusData = {
      ...baseStatus,
      state: "Idle",
      config_a: null,
      config_b: null,
      modem_a: null,
      modem_b: null,
      connected_a: false,
      connected_b: false,
    };
    render(<RouterStatusBar status={idleStatus} />);
    expect(screen.getByTestId("route-status-row")).toHaveTextContent("Idle");
  });
});
