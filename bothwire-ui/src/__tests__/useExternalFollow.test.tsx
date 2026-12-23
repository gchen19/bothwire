import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback, type EventName } from "@tauri-apps/api/event";
import {
  useExternalFollow,
  appendBounded,
  appendEntry,
  MAX_RX_CHARS,
} from "../hooks/useExternalFollow";

/** Event handlers registered by the hook, keyed by event name. */
type Handler = (event: { payload: unknown }) => void;
const handlers = new Map<string, Handler[]>();

function emit(name: string, payload: unknown) {
  act(() => {
    (handlers.get(name) || []).forEach((h) => h({ payload }));
  });
}

function Probe({ sessionId }: { sessionId: string | null }) {
  const { attached, rxText, hexEntries, ended, error } = useExternalFollow(sessionId);
  return (
    <div>
      <span data-testid="attached">{String(attached)}</span>
      <span data-testid="ended">{String(ended)}</span>
      <span data-testid="error">{error ?? ""}</span>
      <span data-testid="rx">{rxText}</span>
      <span data-testid="hex-count">{hexEntries.length}</span>
    </div>
  );
}

describe("useExternalFollow (gh #226)", () => {
  beforeEach(() => {
    // Call history is asserted per test (e.g. "never attaches without a
    // session"), so it must not carry over between them.
    vi.clearAllMocks();
    handlers.clear();
    // Typed against `listen`'s real signature rather than `never`, so a change
    // to the Tauri event API surfaces here instead of being cast away (gh #249).
    vi.mocked(listen).mockImplementation(((
      name: EventName,
      handler: EventCallback<unknown>,
    ) => {
      const list = handlers.get(name) || [];
      list.push(handler as unknown as Handler);
      handlers.set(name, list);
      return Promise.resolve(() => {});
    }) as typeof listen);
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "external_follow_start") return Promise.resolve({ started: true });
      return Promise.resolve(undefined as never);
    });
  });

  it("attaches on mount and detaches on unmount", async () => {
    const { unmount } = render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("attached")).toHaveTextContent("true"));
    expect(invoke).toHaveBeenCalledWith("external_follow_start", { sessionId: "sess-1" });

    unmount();
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_follow_stop", { sessionId: "sess-1" })
    );
  });

  it("accumulates rx text and hex entries", async () => {
    render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("attached")).toHaveTextContent("true"));

    emit("external-rx", { sessionId: "sess-1", data: { text: "AT" } });
    emit("external-rx", { sessionId: "sess-1", data: { text: "+OK\r\n" } });
    emit("external-hex", {
      sessionId: "sess-1",
      data: { offset: 0, hex: "41 54", ascii: "AT", direction: "RX", timestamp: "t" },
    });

    expect(screen.getByTestId("rx")).toHaveTextContent("AT+OK");
    expect(screen.getByTestId("hex-count")).toHaveTextContent("1");
  });

  /** A late event from the session we just left must not land in the new view. */
  it("ignores events for other sessions", async () => {
    render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("attached")).toHaveTextContent("true"));

    emit("external-rx", { sessionId: "sess-2", data: { text: "not mine" } });
    expect(screen.getByTestId("rx")).toHaveTextContent("");
  });

  it("reports when the far side goes away", async () => {
    render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("attached")).toHaveTextContent("true"));

    emit("external-follow-ended", { sessionId: "sess-1", data: null });
    expect(screen.getByTestId("ended")).toHaveTextContent("true");
    expect(screen.getByTestId("attached")).toHaveTextContent("false");
  });

  it("surfaces an attach failure instead of silently showing nothing", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "external_follow_start") return Promise.reject("no longer listening");
      return Promise.resolve(undefined as never);
    });
    render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("error")).toHaveTextContent("no longer listening"));
    expect(screen.getByTestId("attached")).toHaveTextContent("false");
  });

  it("resets the buffers when the selected session changes", async () => {
    const { rerender } = render(<Probe sessionId="sess-1" />);
    await waitFor(() => expect(screen.getByTestId("attached")).toHaveTextContent("true"));
    emit("external-rx", { sessionId: "sess-1", data: { text: "first" } });
    expect(screen.getByTestId("rx")).toHaveTextContent("first");

    rerender(<Probe sessionId="sess-2" />);
    await waitFor(() => expect(screen.getByTestId("rx")).toHaveTextContent(""));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_follow_stop", { sessionId: "sess-1" })
    );
  });

  it("does not attach without a session", () => {
    render(<Probe sessionId={null} />);
    expect(invoke).not.toHaveBeenCalledWith("external_follow_start", expect.anything());
  });
});

describe("stream buffers stay bounded", () => {
  it("trims rx text from the front", () => {
    const text = appendBounded("x".repeat(MAX_RX_CHARS), "yy");
    expect(text.length).toBe(MAX_RX_CHARS);
    expect(text.endsWith("yy")).toBe(true);
  });

  it("drops the oldest hex entries past the cap", () => {
    let entries: number[] = [];
    for (let i = 0; i < 12; i++) entries = appendEntry(entries, i, 10);
    expect(entries).toHaveLength(10);
    expect(entries[0]).toBe(2);
    expect(entries[9]).toBe(11);
  });
});
