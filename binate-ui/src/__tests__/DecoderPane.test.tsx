import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import DecoderPane from "../components/DecoderPane";

const mockInvoke = vi.mocked(invoke);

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
});
