import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import MacroList from "../components/MacroList";
import { createRef } from "react";

describe("MacroList", () => {
  const anchorRef = createRef<HTMLButtonElement>();

  const defaultProps = {
    open: true,
    onClose: vi.fn(),
    onEditMacros: vi.fn(),
    anchorRef: anchorRef,
  };

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([]);
  });

  it("renders when open", () => {
    render(<MacroList {...defaultProps} />);
    expect(screen.getByTestId("macro-list")).toBeInTheDocument();
  });

  it("does not render when closed", () => {
    render(<MacroList {...defaultProps} open={false} />);
    expect(screen.queryByTestId("macro-list")).not.toBeInTheDocument();
  });

  it("shows Edit button", () => {
    render(<MacroList {...defaultProps} />);
    expect(screen.getByTestId("edit-macros-btn")).toBeInTheDocument();
  });

  it("shows empty state when no macros", () => {
    render(<MacroList {...defaultProps} />);
    expect(
      screen.getByText(/No macros defined/)
    ).toBeInTheDocument();
  });

  it("renders macro entries with run buttons", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([
      {
        id: "m1",
        name: "Macro One",
        actions: [{ action_type: "send", text: "hi", delay_ms: null }],
        shortcut_number: 3,
      },
      {
        id: "m2",
        name: "Macro Two",
        actions: [
          { action_type: "delay", text: null, delay_ms: 100 },
        ],
        shortcut_number: null,
      },
    ]);
    render(<MacroList {...defaultProps} />);

    await vi.waitFor(() => {
      expect(screen.getByText("Macro One")).toBeInTheDocument();
      expect(screen.getByText("Macro Two")).toBeInTheDocument();
    });

    const runButtons = screen.getAllByTestId("run-macro-btn");
    expect(runButtons.length).toBe(2);

    // Check shortcut display
    expect(screen.getByText("Ctrl+3")).toBeInTheDocument();
  });

  it("calls onEditMacros when Edit is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<MacroList {...defaultProps} />);
    await user.click(screen.getByTestId("edit-macros-btn"));
    expect(defaultProps.onEditMacros).toHaveBeenCalled();
    expect(defaultProps.onClose).toHaveBeenCalled();
  });

  it("re-fetches macros when refreshSignal changes (gh #120)", async () => {
    const mock = invoke as ReturnType<typeof vi.fn>;
    const { rerender } = render(
      <MacroList {...defaultProps} refreshSignal={0} />
    );

    await vi.waitFor(() => {
      expect(mock).toHaveBeenCalledWith("macro_list");
    });
    const initialCalls = mock.mock.calls.filter(
      (c) => c[0] === "macro_list"
    ).length;

    // Simulate the MacroEditor firing onMacrosChanged -> App bumps the signal.
    rerender(<MacroList {...defaultProps} refreshSignal={1} />);

    await vi.waitFor(() => {
      const calls = mock.mock.calls.filter((c) => c[0] === "macro_list").length;
      expect(calls).toBe(initialCalls + 1);
    });
  });
});
