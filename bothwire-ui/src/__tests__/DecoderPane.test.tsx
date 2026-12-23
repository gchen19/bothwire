import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, fireEvent } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import DecoderPane from "../components/DecoderPane";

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

/** 1000 decoded messages ("MSG 0".."MSG 999"), each with one parsed field. */
function makeMessages(count = 1000) {
  return Array.from({ length: count }, (_, i) => ({
    decoder_name: "AT",
    summary: `MSG ${i}`,
    raw: `msg-${i}`,
    fields: [{ name: "F", value: `val ${i}` }],
    direction: i % 2 === 0 ? "TX" : "RX",
    timestamp: 1700000000000 + i,
    color: "cyan",
  }));
}

/** Mock decoder_messages honoring `since` so polls never duplicate rows. */
function mockMessages(all: ReturnType<typeof makeMessages>) {
  mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd === "decoder_list") return [];
    if (cmd === "decoder_messages") {
      const since = (args as { since?: number })?.since ?? 0;
      return all.filter((m) => m.timestamp >= since);
    }
    return undefined;
  });
}

describe("DecoderPane", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    // Default: empty decoder list and no messages
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list") return [];
      if (cmd === "decoder_messages") return [];
      return undefined;
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    restoreViewportHeight();
  });

  it("renders the decoder pane container", () => {
    render(<DecoderPane />);
    expect(screen.getByTestId("decoder-pane")).toBeInTheDocument();
  });

  it("shows 'No decoded messages' when empty", () => {
    render(<DecoderPane />);
    expect(screen.getByText("No decoded messages")).toBeInTheDocument();
  });

  it("has a search input", () => {
    render(<DecoderPane />);
    expect(screen.getByTestId("decoder-search")).toBeInTheDocument();
  });

  it("has auto-scroll and clear buttons", () => {
    render(<DecoderPane />);
    expect(screen.getByTestId("decoder-autoscroll-toggle")).toBeInTheDocument();
    expect(screen.getByTestId("decoder-clear-btn")).toBeInTheDocument();
  });

  it("shows decoder list in selector when decoders exist", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list")
        return [
          { id: "at", name: "AT Commands", enabled: true },
          { id: "nmea", name: "NMEA", enabled: false },
        ];
      if (cmd === "decoder_messages") return [];
      return undefined;
    });

    render(<DecoderPane />);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const selector = screen.getByTestId("decoder-selector");
    expect(selector).toBeInTheDocument();
  });

  it("renders decoded messages", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list") return [];
      if (cmd === "decoder_messages")
        return [
          {
            decoder_name: "AT",
            summary: "AT+GMR",
            raw: "AT+GMR\r\n",
            fields: [{ name: "Command", value: "AT+GMR" }],
            direction: "TX",
            timestamp: 1700000000000,
            color: "cyan",
          },
        ];
      return undefined;
    });

    render(<DecoderPane />);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    expect(screen.getByTestId("decoder-message")).toBeInTheDocument();
    expect(screen.getByTestId("decoder-name")).toHaveTextContent("AT");
    expect(screen.getByTestId("decoder-summary")).toHaveTextContent("AT+GMR");
  });

  it("keeps the right message expanded after a search re-filters the list", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list") return [];
      if (cmd === "decoder_messages")
        return [
          {
            decoder_name: "AT",
            summary: "AAA",
            raw: "aaa",
            fields: [{ name: "F", value: "valA" }],
            direction: "TX",
            timestamp: 1700000000000,
            color: "cyan",
          },
          {
            decoder_name: "AT",
            summary: "BBB",
            raw: "bbb",
            fields: [{ name: "F", value: "valB" }],
            direction: "RX",
            timestamp: 1700000000001,
            color: "green",
          },
        ];
      return undefined;
    });

    const { fireEvent } = await import("@testing-library/react");
    render(<DecoderPane />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    // Expand the SECOND message (BBB) — clicking its summary bubbles to the
    // header's onClick.
    fireEvent.click(screen.getByText("BBB"));
    expect(screen.getByText("valB")).toBeInTheDocument();

    // Filter to only BBB. It is now the first (and only) row — with the old
    // index-keyed expand state it would collapse; content-stable keying keeps it
    // expanded.
    fireEvent.change(screen.getByTestId("decoder-search"), {
      target: { value: "BBB" },
    });
    expect(screen.getByText("valB")).toBeInTheDocument();
    expect(screen.queryByText("valA")).toBeNull();
  });

  // gh #305. Same shape as HexView's poll: the cursor only moves when a response
  // lands, so a tick that fires mid-request fetches the same messages again and
  // every one of them is listed twice.
  it("does not start another poll while one is still in flight", async () => {
    let release: (v: unknown) => void = () => {};
    const polls: unknown[] = [];
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === "decoder_list") return [];
      if (cmd !== "decoder_messages") return undefined;
      polls.push(args);
      // The first response is slow — longer than several poll intervals.
      if (polls.length === 1) await new Promise((res) => (release = res));
      return (args as { since: number }).since === 0 ? makeMessages(1) : [];
    });

    render(<DecoderPane />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500); // five ticks' worth
    });
    expect(polls).toEqual([{ since: 0, limit: 200 }]);

    await act(async () => {
      release(undefined);
      await vi.advanceTimersByTimeAsync(600);
    });
    // Polling resumes, from the advanced cursor, and the message appears once.
    expect(polls.at(-1)).toEqual({ since: 1700000000001, limit: 200 });
    expect(screen.getAllByText("MSG 0")).toHaveLength(1);
  });

  describe("virtualization", () => {
    // COLLAPSED_ROW_HEIGHT = 24, OVERSCAN = 20 (DecoderPane.tsx)

    it("mounts only the windowed rows for a long list", async () => {
      mockMessages(makeMessages());
      setViewportHeight(240); // 10 rows visible

      render(<DecoderPane />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      // 10 visible + 20 overscan below (auto-scroll lands at scrollTop 0 in
      // jsdom because scrollHeight is 0)
      const rows = screen.getAllByTestId("decoder-message");
      expect(rows).toHaveLength(30);
      expect(rows[0]).toHaveTextContent("MSG 0");
      expect(rows[29]).toHaveTextContent("MSG 29");

      // Bottom spacer stands in for the remaining 970 rows.
      const content = screen.getByTestId("decoder-pane-content");
      const spacer = content.lastElementChild as HTMLElement;
      expect(spacer.getAttribute("aria-hidden")).toBe("true");
      expect(spacer.style.height).toBe(`${(1000 - 30) * 24}px`);
    });

    it("shifts the window on scroll", async () => {
      mockMessages(makeMessages());
      setViewportHeight(240);

      render(<DecoderPane />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      fireEvent.scroll(screen.getByTestId("decoder-pane-content"), {
        target: { scrollTop: 4800 },
      });

      // start = floor(4800/24) - 20 = 180; end = ceil(5040/24) + 20 = 230
      const rows = screen.getAllByTestId("decoder-message");
      expect(rows[0]).toHaveTextContent("MSG 180");
      expect(rows[rows.length - 1]).toHaveTextContent("MSG 229");
      expect(screen.queryByText("MSG 0")).toBeNull();

      const content = screen.getByTestId("decoder-pane-content");
      const topSpacer = content.firstElementChild as HTMLElement;
      expect(topSpacer.getAttribute("aria-hidden")).toBe("true");
      expect(topSpacer.style.height).toBe(`${180 * 24}px`);
    });

    it("falls back to rendering every row when viewport height is unknown", async () => {
      mockMessages(makeMessages());
      // No setViewportHeight: jsdom clientHeight stays 0.

      render(<DecoderPane />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      expect(screen.getAllByTestId("decoder-message")).toHaveLength(1000);
    });

    it("expand/collapse still works on a virtualized row", async () => {
      mockMessages(makeMessages());
      setViewportHeight(240);

      render(<DecoderPane />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      // Expand a mounted row — switches windowing to the variable-height path.
      fireEvent.click(screen.getByText("MSG 5"));
      expect(screen.getByText("val 5")).toBeInTheDocument();
      // The list stays windowed (not a full render).
      expect(
        screen.getAllByTestId("decoder-message").length
      ).toBeLessThan(1000);

      // Collapse again.
      fireEvent.click(screen.getByText("MSG 5"));
      expect(screen.queryByText("val 5")).toBeNull();
    });

    it("windows the filtered list, not the raw list", async () => {
      mockMessages(makeMessages());
      setViewportHeight(240);

      render(<DecoderPane />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      // "MSG 1" matches MSG 1, MSG 10-19, MSG 100-199 → 111 messages.
      fireEvent.change(screen.getByTestId("decoder-search"), {
        target: { value: "MSG 1" },
      });

      const rows = screen.getAllByTestId("decoder-message");
      expect(rows).toHaveLength(30); // still one window, over the filtered set
      expect(rows[0]).toHaveTextContent("MSG 1");

      // Spacer covers the 81 filtered-out-of-window rows — sized from the
      // filtered count (111), not the full 1000.
      const content = screen.getByTestId("decoder-pane-content");
      const spacer = content.lastElementChild as HTMLElement;
      expect(spacer.style.height).toBe(`${(111 - 30) * 24}px`);
    });
  });
});
