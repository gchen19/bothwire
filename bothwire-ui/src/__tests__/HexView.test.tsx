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

  // gh #341: the header used to read "Cmd+F to search", and there is no hex
  // search — no field, no handler. Advertise only what exists.
  it("advertises no search, because it has none", () => {
    mockInvoke.mockResolvedValue({ entries: [], total_entries: 0, rx_bytes: 0, tx_bytes: 0 });
    render(<HexView visible={true} />);
    const pane = screen.getByTestId("hex-view");
    expect(pane.textContent).not.toMatch(/search/i);
    expect(screen.queryByRole("searchbox")).toBeNull();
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
          // As hex_store.rs formats it.
          ascii: "|AT..            |",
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
    expect(asciiCols[0].textContent).toBe("|AT..            |"); // one bar on each side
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

  // The router's pane once sent `hex_clear`, which is about a terminal session:
  // with one open beside the router, it wiped that device's data (gh #357).
  it("clear empties the router's pane without touching any session", async () => {
    mockInvoke.mockImplementation((async (_cmd: string, args: { sinceIndex: number }) => ({
      entries:
        args.sinceIndex === 0
          ? [{ direction: "RX", offset: 0, hex: "4F 4B", ascii: "|OK|", timestamp: 1 }]
          : [],
      total_entries: 1,
      rx_bytes: 2,
      tx_bytes: 0,
    })) as unknown as typeof invoke);

    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    render(<HexView visible={true} routerMode />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(screen.getByText("OK")).toBeInTheDocument();

    await user.click(screen.getByTestId("hex-clear-btn"));
    // Still empty after the next polls: the old rows are not fetched again.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(500);
    });
    expect(screen.queryByText("OK")).not.toBeInTheDocument();
    const commands = new Set(mockInvoke.mock.calls.map((c) => c[0]));
    expect(commands).not.toContain("hex_clear");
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

  it("applies custom color rules, with value rules winning over ranges", async () => {
    // Rules: a broad range covering all control bytes, plus an exact single-value
    // rule for 0x02 (STX). The narrower value rule must win for 0x02.
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_settings") {
        return {
          hex_color_rules: [
            { start: 0x00, end: 0x1f, color: "#112233", label: "control range" },
            { start: 0x02, end: 0x02, color: "#ff8800", label: "STX" },
          ],
        };
      }
      // hex_dump / router_hex_dump
      return {
        entries: [
          {
            direction: "RX",
            offset: 0,
            hex: "02 03 41",
            ascii: "|..A|",
            timestamp: 0,
          },
        ],
        total_entries: 1,
        rx_bytes: 3,
        tx_bytes: 0,
      };
    });

    render(<HexView visible={true} />);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const bytesCol = screen.getAllByTestId("hex-bytes")[0];
    const spans = Array.from(bytesCol.querySelectorAll("span"));
    const byText = (t: string) =>
      spans.find((s) => s.textContent?.trim() === t) as HTMLElement;

    // 0x02 → exact value rule (#ff8800) beats the overlapping range
    expect(byText("02").style.color).toBe("rgb(255, 136, 0)");
    // 0x03 → only the range matches (#112233)
    expect(byText("03").style.color).toBe("rgb(17, 34, 51)");
    // 0x41 → no rule; falls back to default palette (printable cyan #55D4FF)
    expect(byText("41").style.color).toBe("rgb(85, 212, 255)");
  });

  it("falls back to the default palette when no rules are configured", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_settings") {
        return { hex_color_rules: [] };
      }
      return {
        entries: [
          {
            direction: "RX",
            offset: 0,
            hex: "0D FF 41",
            ascii: "|..A|",
            timestamp: 0,
          },
        ],
        total_entries: 1,
        rx_bytes: 3,
        tx_bytes: 0,
      };
    });

    render(<HexView visible={true} />);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const bytesCol = screen.getAllByTestId("hex-bytes")[0];
    const spans = Array.from(bytesCol.querySelectorAll("span"));
    const byText = (t: string) =>
      spans.find((s) => s.textContent?.trim() === t) as HTMLElement;

    expect(byText("0D").style.color).toBe("rgb(255, 85, 85)"); // control → red
    expect(byText("FF").style.color).toBe("rgb(255, 255, 85)"); // high → yellow
    expect(byText("41").style.color).toBe("rgb(85, 212, 255)"); // printable → cyan
  });

  // gh #305. The cursor only advances when a response lands, so a tick that
  // fires mid-request asks for the same rows again. A large backlog makes the
  // response slower than the 200 ms interval, the duplicates each cost another
  // large parse, and the requests pile up until the webview stops answering.
  it("does not start another poll while one is still in flight", async () => {
    let release: (v: unknown) => void = () => {};
    const dumps: unknown[] = [];
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd !== "hex_dump") return {};
      dumps.push(args);
      // The first response is slow — longer than several poll intervals.
      if (dumps.length === 1) await new Promise((res) => (release = res));
      const since = (args as { sinceIndex: number }).sinceIndex;
      return {
        entries: since === 0 ? [{ direction: "RX", offset: 0, hex: "41", ascii: "|A|", timestamp: 0 }] : [],
        total_entries: 1,
        rx_bytes: 1,
        tx_bytes: 0,
      };
    });

    render(<HexView visible={true} />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000); // five ticks' worth
    });
    // Unguarded, this is six requests, all for `sinceIndex: 0`.
    expect(dumps).toEqual([{ sinceIndex: 0 }]);

    await act(async () => {
      release(undefined);
      await vi.advanceTimersByTimeAsync(250);
    });
    // Polling resumes, from the advanced cursor, and the row appears once.
    expect(dumps.at(-1)).toEqual({ sinceIndex: 1 });
    expect(screen.getAllByTestId("hex-bytes")).toHaveLength(1);
  });
});
