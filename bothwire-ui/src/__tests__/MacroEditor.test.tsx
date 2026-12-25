import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import MacroEditor from "../components/MacroEditor";

describe("MacroEditor", () => {
  const defaultProps = {
    open: true,
    onClose: vi.fn(),
    onMacrosChanged: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([]);
  });

  it("renders when open", () => {
    render(<MacroEditor {...defaultProps} />);
    expect(screen.getByTestId("macro-editor")).toBeInTheDocument();
    expect(screen.getByText("Macros")).toBeInTheDocument();
  });

  it("does not render when closed", () => {
    render(<MacroEditor {...defaultProps} open={false} />);
    expect(screen.queryByTestId("macro-editor")).not.toBeInTheDocument();
  });

  it("shows New button", () => {
    render(<MacroEditor {...defaultProps} />);
    expect(screen.getByTestId("new-macro-btn")).toBeInTheDocument();
  });

  it("shows form fields when New is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<MacroEditor {...defaultProps} />);
    await user.click(screen.getByTestId("new-macro-btn"));
    expect(screen.getByTestId("macro-name-input")).toBeInTheDocument();
    expect(screen.getByTestId("macro-shortcut-select")).toBeInTheDocument();
    expect(screen.getByTestId("add-action-btn")).toBeInTheDocument();
    expect(screen.getByTestId("save-macro-btn")).toBeInTheDocument();
  });

  it("names the Name, Shortcut and action type fields", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<MacroEditor {...defaultProps} />);
    await user.click(screen.getByTestId("new-macro-btn"));
    expect(screen.getByRole("textbox", { name: "Name" })).toBe(screen.getByTestId("macro-name-input"));
    expect(screen.getByRole("combobox", { name: "Shortcut" })).toBe(
      screen.getByTestId("macro-shortcut-select")
    );
    expect(screen.getByRole("combobox", { name: "Action type" })).toBeInTheDocument();
  });

  it("has save and cancel buttons in form", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<MacroEditor {...defaultProps} />);
    await user.click(screen.getByTestId("new-macro-btn"));
    expect(screen.getByTestId("save-macro-btn")).toBeInTheDocument();
    expect(screen.getByText("Cancel")).toBeInTheDocument();
  });

  it("shows placeholder when no macro selected", () => {
    render(<MacroEditor {...defaultProps} />);
    expect(
      screen.getByText(/Select a macro to edit/)
    ).toBeInTheDocument();
  });

  it("shows empty state when no macros", () => {
    render(<MacroEditor {...defaultProps} />);
    expect(screen.getByText("No macros defined")).toBeInTheDocument();
  });

  it("renders macro list from backend", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([
      {
        id: "m1",
        name: "Test Macro",
        actions: [{ action_type: "send", text: "hello", delay_ms: null }],
        shortcut_number: 1,
      },
    ]);
    render(<MacroEditor {...defaultProps} />);
    // Wait for useEffect to load
    await vi.waitFor(() => {
      expect(screen.getByText("Test Macro")).toBeInTheDocument();
    });
  });
});
