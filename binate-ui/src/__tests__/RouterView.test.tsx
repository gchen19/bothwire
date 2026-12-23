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
    if (cmd === "router_decoder_list" || cmd === "router_decoder_messages") return [];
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

  // gh #305. Same shape as HexView's poll: the cursor only moves when a response
  // lands, so a tick that fires mid-request fetches the same traffic again and
  // every row of it is listed twice.
  it("does not start another poll while one is still in flight", async () => {
    let release: (v: unknown) => void = () => {};
    const polls: unknown[] = [];
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd !== "router_traffic") return null;
      polls.push(args);
      // The first response is slow — longer than several poll intervals.
      if (polls.length === 1) await new Promise((res) => (release = res));
      return (args as { since: number }).since === 0 ? makeTraffic(1) : [];
    });

    const { container } = render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1250); // five ticks' worth
    });
    expect(polls).toEqual([{ since: 0 }]);

    await act(async () => {
      release(undefined);
      await vi.advanceTimersByTimeAsync(300);
    });
    // Polling resumes, from the advanced cursor, and the row appears once.
    expect(polls.at(-1)).toEqual({ since: 1 });
    expect(container.querySelectorAll(".traffic-row")).toHaveLength(1);
  });

  // gh #304. Opening a side pane used to swap JSX branches, which gave the log a
  // new DOM node scrolled to 0 while the component still held the old offset, so
  // the window it mounted was thousands of pixels below the view: a blank log.
  it("keeps the same log element when the side panes open and close", async () => {
    mockTraffic(makeTraffic(300));
    const { rerender } = render(<RouterView visible={true} showHex={false} showDecoder={false} />);
    const log = await screen.findByTestId("router-traffic-log");
    for (const [hex, decoder] of [[true, false], [true, true], [false, true], [false, false]]) {
      await act(async () => {
        rerender(<RouterView visible={true} showHex={hex} showDecoder={decoder} />);
      });
      expect(screen.getByTestId("router-traffic-log")).toBe(log);
    }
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

  // ── Auto-scroll (gh #279) ─────────────────────────────────────────────────
  //
  // `autoScroll` had no setter, so the traffic log followed forever: on a busy
  // bus the line you were reading scrolled off exactly when it mattered.

  describe("auto-scroll", () => {
    /** Render with traffic and let the first poll land. */
    async function renderLog() {
      mockTraffic(makeTraffic(50));
      setViewportHeight(200);
      await act(async () => {
        render(<RouterView visible={true} showHex={false} showDecoder={false} />);
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });
    }

    afterEach(() => restoreViewportHeight());

    it("follows new traffic by default, and says so", async () => {
      await renderLog();
      const toggle = screen.getByTestId("router-autoscroll-toggle");
      expect(toggle).toHaveAttribute("aria-pressed", "true");
    });

    it("can be turned off — the whole point of the control", async () => {
      await renderLog();
      const toggle = screen.getByTestId("router-autoscroll-toggle");
      await act(async () => {
        fireEvent.click(toggle);
      });
      expect(screen.getByTestId("router-autoscroll-toggle")).toHaveAttribute(
        "aria-pressed",
        "false",
      );
    });

    it("pauses when the user scrolls up", async () => {
      // Reaching for the scrollbar is the gesture that means "stop moving", so
      // it is the one that stops it — by the time you have found the button on
      // a busy bus, the line you wanted is gone.
      await renderLog();
      const log = document.querySelector(".router-log")!;
      Object.defineProperty(log, "scrollHeight", { configurable: true, value: 1000 });
      await act(async () => {
        fireEvent.scroll(log, { target: { scrollTop: 100 } });
      });
      expect(screen.getByTestId("router-autoscroll-toggle")).toHaveAttribute(
        "aria-pressed",
        "false",
      );
    });

    it("resumes when the user scrolls back to the bottom", async () => {
      await renderLog();
      const log = document.querySelector(".router-log")!;
      Object.defineProperty(log, "scrollHeight", { configurable: true, value: 1000 });
      await act(async () => {
        fireEvent.scroll(log, { target: { scrollTop: 100 } });
      });
      await act(async () => {
        fireEvent.scroll(log, { target: { scrollTop: 800 } });
      });
      // 1000 - 800 - 200 = 0, within the slack.
      expect(screen.getByTestId("router-autoscroll-toggle")).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    });

    it("does not unpin itself when it scrolls to follow new traffic", async () => {
      // The auto-scroll effect sets scrollTop, which fires the same scroll
      // event a drag does. Without distinguishing the two, appending a row
      // would immediately turn following off.
      await renderLog();
      const log = document.querySelector(".router-log")!;
      Object.defineProperty(log, "scrollHeight", { configurable: true, value: 1000 });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
      });
      expect(screen.getByTestId("router-autoscroll-toggle")).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    });
  });
});
