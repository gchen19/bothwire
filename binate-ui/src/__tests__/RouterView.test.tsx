import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import RouterView from "../components/RouterView";

const mockInvoke = vi.mocked(invoke);

describe("RouterView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    // Default mock responses
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "router_status") {
        return {
          state: "Idle",
          bytes_a_to_b: 0,
          bytes_b_to_a: 0,
          port_a: "",
          port_b: "",
          entry_count: 0,
        };
      }
      if (cmd === "router_traffic") {
        return [];
      }
      if (cmd === "router_decoder_list" || cmd === "decoder_list") {
        return [];
      }
      if (cmd === "router_decoder_messages" || cmd === "decoder_messages") {
        return [];
      }
      if (cmd === "router_hex_dump" || cmd === "hex_dump") {
        return { entries: [], total_entries: 0, rx_bytes: 0, tx_bytes: 0 };
      }
      return null;
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders the router view container when visible", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    });
    expect(screen.getByTestId("router-view")).toBeInTheDocument();
  });

  it("does not render when not visible", () => {
    render(<RouterView visible={false} showHex={false} showDecoder={false} />);
    expect(screen.queryByTestId("router-view")).not.toBeInTheDocument();
  });

  it("shows the Router label and state", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    });
    expect(screen.getByText("Router")).toBeInTheDocument();
    expect(screen.getByTestId("router-state")).toBeInTheDocument();
  });

  it("shows traffic table with entries when running", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "router_status") {
        return {
          state: "Running",
          bytes_a_to_b: 5,
          bytes_b_to_a: 3,
          port_a: "/dev/ttyUSB0",
          port_b: "/dev/ttyUSB1",
          entry_count: 2,
        };
      }
      if (cmd === "router_traffic") {
        return [
          {
            direction: "A\u2192B",
            data: [0x48, 0x65, 0x6c, 0x6c, 0x6f],
            timestamp: 1700000000.123,
            index: 0,
          },
          {
            direction: "B\u2192A",
            data: [0x4f, 0x4b],
            timestamp: 1700000001.456,
            index: 1,
          },
        ];
      }
      return null;
    });

    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });

    const aToBElements = screen.getAllByText(/A.*B/);
    expect(aToBElements.length).toBeGreaterThan(0);
  });

  it("has search input and direction filter", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    });
    expect(screen.getByTestId("router-search")).toBeInTheDocument();
    expect(screen.getByTestId("segmented-control")).toBeInTheDocument();
  });

  it("shows empty state when idle", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    });
    expect(screen.getByText(/start the router/i)).toBeInTheDocument();
  });

  it("renders hex view when showHex is true", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={true} showDecoder={false} />);
    });
    expect(screen.getByTestId("hex-view")).toBeInTheDocument();
  });

  it("renders decoder pane when showDecoder is true", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={false} showDecoder={true} />);
    });
    expect(screen.getByTestId("decoder-pane")).toBeInTheDocument();
  });

  it("renders both hex and decoder when both are true", async () => {
    await act(async () => {
      render(<RouterView visible={true} showHex={true} showDecoder={true} />);
    });
    expect(screen.getByTestId("hex-view")).toBeInTheDocument();
    expect(screen.getByTestId("decoder-pane")).toBeInTheDocument();
  });
});
