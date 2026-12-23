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
    index: i,
    decoder_name: "AT",
    summary: `MSG ${i}`,
    raw: `msg-${i}`,
    fields: [{ name: "F", value: `val ${i}` }],
    direction: i % 2 === 0 ? "tx" : "rx",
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
      return all.filter((m) => m.index >= since);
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
            index: 0,
            decoder_name: "AT",
            summary: "AT+GMR",
            raw: "AT+GMR\r\n",
            fields: [{ name: "Command", value: "AT+GMR" }],
            direction: "tx",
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

  it("tells sent messages from received ones", async () => {
    // The directions as the backend writes them.
    const message = (direction: string, raw: string, index: number) => ({
      index,
      decoder_name: "AT Commands",
      summary: raw,
      raw,
      fields: [],
      direction,
      timestamp: 1700000000000,
      color: "cyan",
    });
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list") return [];
      if (cmd === "decoder_messages") return [message("tx", "AT", 0), message("rx", "OK", 1)];
      return undefined;
    });

    render(<DecoderPane />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    const [sent, received] = screen.getAllByTestId("decoder-direction");
    expect(sent).toHaveTextContent("TX");
    expect(sent).toHaveClass("hex-dir-tx");
    expect(received).toHaveTextContent("RX");
    expect(received).toHaveClass("hex-dir-rx");
  });

  it("keeps the right message expanded after a search re-filters the list", async () => {
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "decoder_list") return [];
      if (cmd === "decoder_messages")
        return [
          {
            index: 0,
            decoder_name: "AT",
            summary: "AAA",
            raw: "aaa",
            fields: [{ name: "F", value: "valA" }],
            direction: "tx",
            timestamp: 1700000000000,
            color: "cyan",
          },
          {
            index: 1,
            decoder_name: "AT",
            summary: "BBB",
            raw: "bbb",
            fields: [{ name: "F", value: "valB" }],
            direction: "rx",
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
    expect(polls.at(-1)).toEqual({ since: 1, limit: 200 });
    expect(screen.getAllByText("MSG 0")).toHaveLength(1);
  });

  it("shows every message of a millisecond, across polls", async () => {
    // Two that differ only in their number, as when the same line is sent twice.
    const [first] = makeMessages(1);
    const all = [first];
    mockMessages(all);
    render(<DecoderPane />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    all.push({ ...first, index: 1 });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    const rows = screen.getAllByTestId("decoder-message");
    expect(rows).toHaveLength(2);
    // They open one at a time.
    fireEvent.click(screen.getAllByText("MSG 0")[1]);
    expect(screen.getAllByText("val 0")).toHaveLength(1);
  });

  describe("Clear", () => {
    const wait = (ms: number) =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
      });
    const rows = () => screen.queryAllByTestId("decoder-message").map((r) => r.textContent);
    const clear = () => fireEvent.click(screen.getAllByTestId("decoder-clear-btn")[0]);

    /** A backend that pages, numbers and clears as the real one does. */
    function mockBackend(count: number) {
      let kept = makeMessages(count);
      const next = { index: count };
      const backend = {
        /** Awaited between reading a page and answering with it. */
        delay: undefined as Promise<void> | undefined,
        /** Awaited between clearing and answering. */
        clearDelay: undefined as Promise<void> | undefined,
        decode: () => kept.push({ ...makeMessages(1)[0], index: next.index, summary: `MSG ${next.index++}` }),
      };
      mockInvoke.mockImplementation(async (cmd: string, args?: unknown) => {
        if (cmd === "decoder_list" || cmd === "router_decoder_list") return [];
        if (cmd === "decoder_messages" || cmd === "router_decoder_messages") {
          const { since, limit } = args as { since: number; limit: number };
          const page = kept.filter((m) => m.index >= since).slice(0, limit);
          await backend.delay;
          return page;
        }
        if (cmd === "decoder_clear" || cmd === "router_decoder_clear") {
          kept = [];
          await backend.clearDelay;
        }
        return undefined;
      });
      return backend;
    }

    it("empties the pane, a backlog it had not shown yet too", async () => {
      const backend = mockBackend(1000);
      render(<DecoderPane sessionId="a" />);
      await wait(10);
      expect(rows()).toHaveLength(200);
      clear();
      await wait(3000);
      expect(rows()).toHaveLength(0);
      expect(mockInvoke).toHaveBeenCalledWith("decoder_clear", { sessionId: "a" });

      backend.decode();
      await wait(600);
      expect(rows()).toEqual([expect.stringContaining("MSG 1000")]);
    });

    it("drops what a poll under way brings back", async () => {
      const backend = mockBackend(3);
      let answer = () => {};
      backend.delay = new Promise((resolve) => (answer = resolve));
      render(<DecoderPane sessionId="a" />);
      await wait(10);
      clear();
      await wait(10);
      backend.decode();
      answer();
      await wait(10);
      expect(rows()).toHaveLength(0);
      // The next poll goes on with what came after Clear.
      await wait(600);
      expect(rows()).toEqual([expect.stringContaining("MSG 3")]);
    });

    it("keeps a message that comes while Clear is under way", async () => {
      const backend = mockBackend(3);
      let answer = () => {};
      backend.clearDelay = new Promise((resolve) => (answer = resolve));
      render(<DecoderPane sessionId="a" />);
      await wait(10);
      clear();
      backend.decode();
      await wait(600);
      answer();
      await wait(600);
      expect(rows()).toEqual([expect.stringContaining("MSG 3")]);
    });

    it("holds when the pane is shown again, and in a second one", async () => {
      mockBackend(3);
      const first = render(<DecoderPane sessionId="a" />);
      await wait(10);
      expect(rows()).toHaveLength(3);
      clear();
      await wait(10);
      render(<DecoderPane sessionId="a" />);
      await wait(600);
      expect(rows()).toHaveLength(0);
      first.unmount();
      render(<DecoderPane sessionId="a" />);
      await wait(600);
      expect(rows()).toHaveLength(0);
    });

    it("clears the router's messages in the router's pane", async () => {
      mockBackend(1000);
      render(<DecoderPane routerMode />);
      await wait(10);
      clear();
      await wait(3000);
      expect(rows()).toHaveLength(0);
      const commands = mockInvoke.mock.calls.map((c) => c[0]);
      expect(commands).toContain("router_decoder_clear");
      expect(commands).not.toContain("decoder_clear");
    });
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
