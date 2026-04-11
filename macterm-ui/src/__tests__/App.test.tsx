import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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

  it("has local echo toggle button", () => {
    render(<App />);
    const echoBtn = screen.getByTestId("echo-toggle");
    expect(echoBtn).toBeInTheDocument();
    expect(screen.getByText("Echo")).toBeInTheDocument();
  });

  it("echo toggle is clickable", async () => {
    const user = userEvent.setup();
    render(<App />);
    const echoBtn = screen.getByTestId("echo-toggle");
    // Should not throw when clicked
    await user.click(echoBtn);
  });

  it("has send file button", () => {
    render(<App />);
    const sendBtn = screen.getByTestId("send-file-btn");
    expect(sendBtn).toBeInTheDocument();
    expect(screen.getByText("Send File")).toBeInTheDocument();
  });

  it("send file button is disabled when not connected", () => {
    render(<App />);
    const sendBtn = screen.getByTestId("send-file-btn");
    expect(sendBtn).toBeDisabled();
  });

  it("has font size controls", () => {
    render(<App />);
    expect(screen.getByTestId("font-size-decrease")).toBeInTheDocument();
    expect(screen.getByTestId("font-size-increase")).toBeInTheDocument();
    expect(screen.getByTestId("font-size-label")).toBeInTheDocument();
    expect(screen.getByText("14px")).toBeInTheDocument();
  });

  it("font size buttons are clickable", async () => {
    const user = userEvent.setup();
    render(<App />);
    const increaseBtn = screen.getByTestId("font-size-increase");
    await user.click(increaseBtn);
    expect(screen.getByText("15px")).toBeInTheDocument();

    const decreaseBtn = screen.getByTestId("font-size-decrease");
    await user.click(decreaseBtn);
    expect(screen.getByText("14px")).toBeInTheDocument();
  });

  it("has hex view toggle button", () => {
    render(<App />);
    const hexToggle = screen.getByTestId("hex-view-toggle");
    expect(hexToggle).toBeInTheDocument();
    expect(screen.getByText("Hex")).toBeInTheDocument();
  });

  it("has decoder toggle button", () => {
    render(<App />);
    const decoderToggle = screen.getByTestId("decoder-toggle");
    expect(decoderToggle).toBeInTheDocument();
    expect(screen.getByText("Decoder")).toBeInTheDocument();
  });

  it("has script toggle button", () => {
    render(<App />);
    const scriptToggle = screen.getByTestId("script-toggle");
    expect(scriptToggle).toBeInTheDocument();
    // "Script" text appears in the toolbar button
    const scriptBtn = screen.getByTestId("script-toggle");
    expect(scriptBtn).toBeInTheDocument();
  });

  it("decoder pane is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("decoder-pane")).not.toBeInTheDocument();
  });

  it("script panel is hidden by default", () => {
    render(<App />);
    expect(screen.queryByTestId("script-panel")).not.toBeInTheDocument();
  });

  it("shows decoder pane when toggled", async () => {
    const user = userEvent.setup();
    render(<App />);
    const decoderToggle = screen.getByTestId("decoder-toggle");
    await user.click(decoderToggle);
    expect(screen.getByTestId("decoder-pane")).toBeInTheDocument();
  });

  it("shows script panel when toggled", async () => {
    const user = userEvent.setup();
    render(<App />);
    const scriptToggle = screen.getByTestId("script-toggle");
    await user.click(scriptToggle);
    expect(screen.getByTestId("script-panel")).toBeInTheDocument();
  });

  it("has log toggle button in toolbar", () => {
    render(<App />);
    const logToggle = screen.getByTestId("log-toggle");
    expect(logToggle).toBeInTheDocument();
    expect(screen.getByText("Log")).toBeInTheDocument();
  });

  it("log toggle is disabled when not connected", () => {
    render(<App />);
    const logToggle = screen.getByTestId("log-toggle");
    expect(logToggle).toBeDisabled();
  });

  it("has log format selector", () => {
    render(<App />);
    const formatSelect = screen.getByTestId("log-format-select");
    expect(formatSelect).toBeInTheDocument();
  });

  it("has settings button in toolbar", () => {
    render(<App />);
    const settingsBtn = screen.getByTestId("settings-toggle");
    expect(settingsBtn).toBeInTheDocument();
    expect(screen.getByText("Settings")).toBeInTheDocument();
  });
});
