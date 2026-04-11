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
    // The app should mount without throwing
  });

  it("has a port selector", () => {
    render(<App />);
    const select = screen.getByRole("combobox");
    expect(select).toBeInTheDocument();
    // Default option should be "Select port..."
    expect(select).toHaveTextContent("Select port...");
  });

  it("has a baud rate input", () => {
    render(<App />);
    const input = screen.getByPlaceholderText("Baud");
    expect(input).toBeInTheDocument();
    expect(input).toHaveValue("115200");
  });

  it("has a Connect button", () => {
    render(<App />);
    const button = screen.getByText("Connect");
    expect(button).toBeInTheDocument();
  });

  it("has a Refresh button", () => {
    render(<App />);
    const button = screen.getByText("Refresh");
    expect(button).toBeInTheDocument();
  });

  it("shows Disconnected status initially", () => {
    render(<App />);
    expect(screen.getByText("Disconnected")).toBeInTheDocument();
  });
});
