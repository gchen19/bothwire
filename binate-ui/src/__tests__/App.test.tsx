import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import App from "../App";

// Shared holder so tests can inspect the last-created mock terminal instance.
const termHolder = vi.hoisted(() => ({ current: null as any }));

// Mock xterm — Terminal constructor needs a DOM element but jsdom doesn't support canvas
vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    options: any = {};
    open = vi.fn();
    loadAddon = vi.fn();
    onData = vi.fn();
    onTitleChange = vi.fn();
    onResize = vi.fn();
    write = vi.fn();
    writeln = vi.fn();
    dispose = vi.fn();
    clear = vi.fn();
    reset = vi.fn();
    cols = 80;
    rows = 24;
    constructor(opts?: any) {
      this.options = opts || {};
      termHolder.current = this;
    }
  }
  return { Terminal: MockTerminal };
});

vi.mock("@xterm/addon-fit", () => {
  class MockFitAddon {
    fit = vi.fn();
    constructor() {}
  }
  return { FitAddon: MockFitAddon };
});

describe("App", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders without crashing", () => {
    render(<App />);
  });

  it("shows the sidebar with Sessions title", () => {
    render(<App />);
    expect(screen.getByText("Sessions")).toBeInTheDocument();
  });

  it("shows the status bar with Disconnected", () => {
    render(<App />);
    expect(screen.getByText("Disconnected")).toBeInTheDocument();
  });

  it("shows empty session state initially", () => {
    render(<App />);
    expect(screen.getByText("No active sessions")).toBeInTheDocument();
  });

  it("hides toolbar when no sessions are active", () => {
    render(<App />);
    // Toolbar buttons should not be present with no sessions
    expect(screen.queryByText("DTR")).not.toBeInTheDocument();
    expect(screen.queryByText("Clear")).not.toBeInTheDocument();
    expect(screen.queryByTestId("hex-view-toggle")).not.toBeInTheDocument();
  });

  it("decoder pane is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("decoder-pane")).not.toBeInTheDocument();
  });

  it("script panel is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("script-panel")).not.toBeInTheDocument();
  });

  it("applies persisted terminal appearance (font size/family/scrollback) to xterm on init", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          font_size: 20,
          font_family: "Fira Code",
          scrollback: 4242,
          line_ending: "cr_to_crlf",
          local_echo: false,
          echo_tx_gray: false,
          theme: "dark",
          layout: "sidebar",
          language: "en",
        } as any);
      }
      return Promise.resolve([] as any);
    });

    render(<App />);

    await waitFor(() => {
      expect(termHolder.current?.options.fontSize).toBe(20);
    });
    expect(termHolder.current.options.scrollback).toBe(4242);
    expect(termHolder.current.options.fontFamily).toContain("Fira Code");
    // Falls back to a monospace chain so a missing font still renders mono.
    expect(termHolder.current.options.fontFamily).toContain("monospace");
  });

  it("mounts TransferProgress (listens for transfer-progress events)", () => {
    render(<App />);
    // TransferProgress registers a `transfer-progress` listener on mount; its
    // presence proves the overlay is wired into the app tree (gh #117).
    const listened = vi
      .mocked(listen)
      .mock.calls.map((c) => c[0]);
    expect(listened).toContain("transfer-progress");
  });

  it("does not render the transfer overlay until a transfer-progress event arrives", () => {
    render(<App />);
    // The overlay stays hidden with no active transfer.
    expect(screen.queryByTestId("transfer-progress")).not.toBeInTheDocument();
    // The transfer dialog is also closed by default.
    expect(screen.queryByTestId("transfer-dialog")).not.toBeInTheDocument();
  });
});
