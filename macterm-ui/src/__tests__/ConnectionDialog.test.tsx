import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import ConnectionDialog from "../components/ConnectionDialog";

describe("ConnectionDialog", () => {
  const defaultProps = {
    open: true,
    onClose: vi.fn(),
    onConnect: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders when open", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("New Connection")).toBeInTheDocument();
  });

  it("does not render when closed", () => {
    render(<ConnectionDialog {...defaultProps} open={false} />);
    expect(screen.queryByText("New Connection")).not.toBeInTheDocument();
  });

  it("shows port dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Port")).toBeInTheDocument();
    expect(screen.getByText("Select port...")).toBeInTheDocument();
  });

  it("shows baud rate options", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Baud Rate")).toBeInTheDocument();
    expect(screen.getByText("9600")).toBeInTheDocument();
    expect(screen.getByText("115200")).toBeInTheDocument();
    expect(screen.getByText("921600")).toBeInTheDocument();
  });

  it("shows data bits dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Data Bits")).toBeInTheDocument();
  });

  it("shows parity dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Parity")).toBeInTheDocument();
  });

  it("shows flow control dropdown", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Flow Control")).toBeInTheDocument();
  });

  it("has Connect and Cancel buttons", () => {
    render(<ConnectionDialog {...defaultProps} />);
    expect(screen.getByText("Connect")).toBeInTheDocument();
    expect(screen.getByText("Cancel")).toBeInTheDocument();
  });

  it("Connect button is disabled when no port selected", () => {
    render(<ConnectionDialog {...defaultProps} />);
    const connectBtn = screen.getByText("Connect");
    expect(connectBtn).toBeDisabled();
  });

  it("calls onClose when Cancel is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ConnectionDialog {...defaultProps} />);
    await user.click(screen.getByText("Cancel"));
    expect(defaultProps.onClose).toHaveBeenCalled();
  });
});
