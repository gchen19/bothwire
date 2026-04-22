import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import HexView from "../components/HexView";

// Type the mock
const mockInvoke = vi.mocked(invoke);

describe("HexView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders the hex view container when visible", () => {
    mockInvoke.mockResolvedValue({
      entries: [],
      total_entries: 0,
      rx_bytes: 0,
      tx_bytes: 0,
    });
    render(<HexView visible={true} />);
    expect(screen.getByTestId("hex-view")).toBeInTheDocument();
  });

  it("does not render when not visible", () => {
    render(<HexView visible={false} />);
    expect(screen.queryByTestId("hex-view")).not.toBeInTheDocument();
  });

  it("shows TX/RX direction labels", async () => {
    mockInvoke.mockResolvedValue({
      entries: [
        {
          direction: "TX",
          offset: 0,
          hex: "41 54 0D 0A",
          ascii: "|AT..|",
          timestamp: 1234567890.0,
        },
        {
          direction: "RX",
          offset: 0,
          hex: "4F 4B 0D 0A",
          ascii: "|OK..|",
          timestamp: 1234567891.0,
        },
      ],
      total_entries: 2,
      rx_bytes: 4,
      tx_bytes: 4,
    });

    render(<HexView visible={true} />);

    // Wait for the async poll to resolve
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const directions = screen.getAllByTestId("hex-direction");
    expect(directions).toHaveLength(2);
    expect(directions[0].textContent).toBe("TX");
    expect(directions[1].textContent).toBe("RX");
  });

  it("shows hex bytes and ASCII columns", async () => {
    mockInvoke.mockResolvedValue({
      entries: [
        {
          direction: "TX",
          offset: 0,
          hex: "41 54 0D 0A",
          ascii: "|AT..|",
          timestamp: 1234567890.0,
        },
      ],
      total_entries: 1,
      rx_bytes: 0,
      tx_bytes: 4,
    });

    render(<HexView visible={true} />);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const hexBytes = screen.getAllByTestId("hex-bytes");
    expect(hexBytes[0].textContent).toContain("41 54 0D 0A");

    const asciiCols = screen.getAllByTestId("hex-ascii");
    expect(asciiCols[0].textContent).toContain("AT");
  });

  it("clear button calls hex_clear and empties entries", async () => {
    vi.useRealTimers();
    const user = userEvent.setup();

    let cleared = false;

    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "hex_dump") {
        if (cleared) {
          return { entries: [], total_entries: 0, rx_bytes: 0, tx_bytes: 0 };
        }
        return {
          entries: [
            {
              direction: "RX",
              offset: 0,
              hex: "FF",
              ascii: "|.|",
              timestamp: 0,
            },
          ],
          total_entries: 1,
          rx_bytes: 1,
          tx_bytes: 0,
        };
      }
      if (cmd === "hex_clear") {
        cleared = true;
        return undefined;
      }
      return undefined;
    });

    render(<HexView visible={true} />);

    // Wait for initial poll
    await act(async () => {
      await new Promise((r) => setTimeout(r, 50));
    });

    expect(screen.getAllByTestId("hex-direction")).toHaveLength(1);

    // Click clear
    const clearBtn = screen.getByTestId("hex-clear-btn");
    await user.click(clearBtn);

    // After clear, entries should be empty (setEntries([]) is called synchronously)
    await act(async () => {
      await new Promise((r) => setTimeout(r, 10));
    });
    expect(screen.queryAllByTestId("hex-direction")).toHaveLength(0);
  });

  it("auto-scroll toggle button exists", () => {
    mockInvoke.mockResolvedValue({
      entries: [],
      total_entries: 0,
      rx_bytes: 0,
      tx_bytes: 0,
    });
    render(<HexView visible={true} />);
    expect(screen.getByTestId("hex-autoscroll-toggle")).toBeInTheDocument();
  });

  it("shows empty state message when no data", () => {
    mockInvoke.mockResolvedValue({
      entries: [],
      total_entries: 0,
      rx_bytes: 0,
      tx_bytes: 0,
    });
    render(<HexView visible={true} />);
    expect(screen.getByText("No data yet")).toBeInTheDocument();
  });
});
