import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import RouterView from "../components/RouterView";

const mockInvoke = vi.mocked(invoke);

/** Pretend scroll viewports are `h` px tall (jsdom has no layout, so
 *  clientHeight is otherwise 0 and components take the full-render fallback). */
function setViewportHeight(h: number) {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => h,
  });
}

function restoreViewportHeight() {
  Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
}

/** 1000 traffic entries alternating A→B ("A" 0x41) and B→A ("B" 0x42). */
function makeTraffic(count = 1000) {
  return Array.from({ length: count }, (_, i) => ({
    direction: i % 2 === 0 ? "A→B" : "B→A",
    data: [i % 2 === 0 ? 0x41 : 0x42],
    timestamp: 1700000000 + i,
    index: i,
  }));
}

/** Mock router commands honoring `since` so polls never duplicate rows. */
function mockTraffic(all: ReturnType<typeof makeTraffic>) {
  mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd === "router_status") {
      return {
        state: "Running",
        bytes_a_to_b: all.length,
        bytes_b_to_a: all.length,
        port_a: "/dev/ttyUSB0",
        port_b: "/dev/ttyUSB1",
        entry_count: all.length,
      };
    }
    if (cmd === "router_traffic") {
      const since = (args as { since?: number })?.since ?? 0;
      return all.filter((e) => e.index >= since);
    }
    return null;
  });
}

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
    restoreViewportHeight();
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

  describe("virtualization", () => {
    // TRAFFIC_ROW_HEIGHT = 20, OVERSCAN = 20 (RouterView.tsx)

    const trafficRows = () =>
      screen
        .getByTestId("router-traffic-log")
        .querySelectorAll<HTMLTableRowElement>("tr.traffic-row");

    it("mounts only the windowed rows for a long traffic log", async () => {
      mockTraffic(makeTraffic());
      setViewportHeight(200); // 10 rows visible

      await act(async () => {
        render(<RouterView visible={true} showHex={false} showDecoder={false} />);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      // 10 visible + 20 overscan (auto-scroll lands at scrollTop 0 in jsdom
      // because scrollHeight is 0)
      const rows = trafficRows();
      expect(rows).toHaveLength(30);

      // Bottom spacer row stands in for the remaining 970 entries.
      const tbody = screen
        .getByTestId("router-traffic-log")
        .querySelector("tbody") as HTMLElement;
      const spacer = tbody.lastElementChild as HTMLElement;
      expect(spacer.getAttribute("aria-hidden")).toBe("true");
      expect((spacer.firstElementChild as HTMLElement).style.height).toBe(
        `${(1000 - 30) * 20}px`
      );
    });

    it("shifts the window on scroll", async () => {
      mockTraffic(makeTraffic());
      setViewportHeight(200);

      await act(async () => {
        render(<RouterView visible={true} showHex={false} showDecoder={false} />);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      fireEvent.scroll(screen.getByTestId("router-traffic-log"), {
        target: { scrollTop: 10000 },
      });

      // start = floor(10000/20) - 20 = 480; end = ceil(10200/20) + 20 = 530
      const rows = trafficRows();
      expect(rows).toHaveLength(50);
      // First mounted row is entry index 480 (timestamps encode the index).
      expect(rows[0].querySelector(".traffic-hex")?.textContent).toBe("41"); // 480 even → A→B
      const tbody = screen
        .getByTestId("router-traffic-log")
        .querySelector("tbody") as HTMLElement;
      const topSpacer = tbody.querySelector("tr[aria-hidden]") as HTMLElement;
      expect((topSpacer.firstElementChild as HTMLElement).style.height).toBe(
        `${480 * 20}px`
      );
    });

    it("falls back to rendering every row when viewport height is unknown", async () => {
      mockTraffic(makeTraffic());
      // No setViewportHeight: jsdom clientHeight stays 0.

      await act(async () => {
        render(<RouterView visible={true} showHex={false} showDecoder={false} />);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      expect(trafficRows()).toHaveLength(1000);
    });

    it("windows the filtered list, not the raw list", async () => {
      mockTraffic(makeTraffic());
      setViewportHeight(200);

      await act(async () => {
        render(<RouterView visible={true} showHex={false} showDecoder={false} />);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      // Search "42" matches only the 500 B→A entries (hex "42").
      fireEvent.change(screen.getByTestId("router-search"), {
        target: { value: "42" },
      });

      const rows = trafficRows();
      expect(rows).toHaveLength(30); // still one window, over the filtered set
      for (const row of rows) {
        expect(row.querySelector(".traffic-hex")?.textContent).toBe("42");
      }

      // Spacer sized from the filtered count (500), not the full 1000.
      const tbody = screen
        .getByTestId("router-traffic-log")
        .querySelector("tbody") as HTMLElement;
      const spacer = tbody.lastElementChild as HTMLElement;
      expect((spacer.firstElementChild as HTMLElement).style.height).toBe(
        `${(500 - 30) * 20}px`
      );
    });
  });
});
