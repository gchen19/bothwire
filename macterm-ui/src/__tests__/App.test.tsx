import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "../App";

// Mock xterm — Terminal constructor needs a DOM element but jsdom doesn't support canvas
vi.mock("@xterm/xterm", () => {
  class MockTerminal {
    open = vi.fn();
    loadAddon = vi.fn();
    onData = vi.fn();
    write = vi.fn();
    writeln = vi.fn();
    dispose = vi.fn();
    clear = vi.fn();
    constructor(_opts?: any) {}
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

  it("has toolbar buttons (DTR, RTS, Break, Clear)", () => {
    render(<App />);
    expect(screen.getByText("DTR")).toBeInTheDocument();
    expect(screen.getByText("RTS")).toBeInTheDocument();
    expect(screen.getByText("Break")).toBeInTheDocument();
    expect(screen.getByText("Clear")).toBeInTheDocument();
  });

  it("shows empty session state initially", () => {
    render(<App />);
    expect(screen.getByText("No active sessions")).toBeInTheDocument();
  });
});
