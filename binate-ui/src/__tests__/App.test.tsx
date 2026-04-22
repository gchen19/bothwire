import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "../App";

// Mock xterm — Terminal constructor needs a DOM element but jsdom doesn't support canvas
vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    options: any = {};
    open = vi.fn();
    loadAddon = vi.fn();
    onData = vi.fn();
    onTitleChange = vi.fn();
    write = vi.fn();
    writeln = vi.fn();
    dispose = vi.fn();
    clear = vi.fn();
    constructor(opts?: any) {
      this.options = opts || {};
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
});
