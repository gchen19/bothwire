import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ProfileManager from "../components/ProfileManager";

describe("ProfileManager", () => {
  const defaultProps = {
    open: true,
    onClose: vi.fn(),
    onConnect: vi.fn(),
    currentSettings: {
      port: "/dev/ttyUSB0",
      baud: 115200,
      dataBits: 8,
      stopBits: 1,
      parity: "none",
      flowControl: "none",
    },
  };

  const mockProfiles = [
    {
      id: "p1",
      name: "Arduino Uno",
      port: "/dev/ttyUSB0",
      baud_rate: 9600,
      data_bits: 8,
      stop_bits: 1,
      parity: "none",
      flow_control: "none",
      last_used: "2024-06-15T12:00:00Z",
    },
    {
      id: "p2",
      name: "ESP32",
      port: "/dev/ttyUSB1",
      baud_rate: 115200,
      data_bits: 8,
      stop_bits: 1,
      parity: "none",
      flow_control: "none",
      last_used: null,
    },
  ];

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue([]);
  });

  it("renders when open", () => {
    render(<ProfileManager {...defaultProps} />);
    expect(screen.getByTestId("profile-manager")).toBeInTheDocument();
    expect(screen.getByText("Connection Profiles")).toBeInTheDocument();
  });

  it("does not render when closed", () => {
    render(<ProfileManager {...defaultProps} open={false} />);
    expect(screen.queryByTestId("profile-manager")).not.toBeInTheDocument();
  });

  it("shows empty state when no profiles", () => {
    render(<ProfileManager {...defaultProps} />);
    expect(
      screen.getByText(/No saved profiles/)
    ).toBeInTheDocument();
  });

  it("shows profiles when loaded", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(mockProfiles);
    render(<ProfileManager {...defaultProps} />);

    await vi.waitFor(() => {
      expect(screen.getByText("Arduino Uno")).toBeInTheDocument();
      expect(screen.getByText("ESP32")).toBeInTheDocument();
    });
  });

  it("has Save Current button", () => {
    render(<ProfileManager {...defaultProps} />);
    expect(screen.getByTestId("save-current-btn")).toBeInTheDocument();
  });

  it("disables Save Current when no current settings", () => {
    render(
      <ProfileManager
        open={true}
        onClose={vi.fn()}
        onConnect={vi.fn()}
      />
    );
    expect(screen.getByTestId("save-current-btn")).toBeDisabled();
  });

  it("has search input", () => {
    render(<ProfileManager {...defaultProps} />);
    expect(screen.getByTestId("profile-search")).toBeInTheDocument();
  });

  it("shows connect, edit, and delete buttons for each profile", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(mockProfiles);
    render(<ProfileManager {...defaultProps} />);

    await vi.waitFor(() => {
      const connectBtns = screen.getAllByTestId("connect-profile-btn");
      const editBtns = screen.getAllByTestId("edit-profile-btn");
      const deleteBtns = screen.getAllByTestId("delete-profile-btn");
      expect(connectBtns.length).toBe(2);
      expect(editBtns.length).toBe(2);
      expect(deleteBtns.length).toBe(2);
    });
  });

  it("shows save form when Save Current is clicked", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ProfileManager {...defaultProps} />);

    await user.click(screen.getByTestId("save-current-btn"));
    expect(screen.getByTestId("save-form")).toBeInTheDocument();
    expect(screen.getByTestId("save-name-input")).toBeInTheDocument();
  });

  // gh #340: "Save as Profile" on a session opens the manager on its save form.
  it("opens on the save form, focused on its named field, with startSaving", async () => {
    render(<ProfileManager {...defaultProps} startSaving />);
    const name = await screen.findByRole("textbox", { name: "Profile name" });
    expect(name).toHaveFocus();
    expect(screen.getByText("/dev/ttyUSB0 @ 115200 baud")).toBeInTheDocument();
  });

  it("ignores startSaving when there are no settings to save", () => {
    render(<ProfileManager {...defaultProps} currentSettings={undefined} startSaving />);
    expect(screen.queryByTestId("save-form")).not.toBeInTheDocument();
  });

  it("edits a profile in a labelled form that takes focus", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(mockProfiles);
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ProfileManager {...defaultProps} />);
    await user.click((await screen.findAllByRole("button", { name: "Edit" }))[0]);
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Arduino Uno");
    for (const label of ["Port", "Baud", "Data Bits", "Stop Bits", "Parity", "Flow Control"]) {
      expect(screen.getByLabelText(label)).toBeInTheDocument();
    }
  });

  it("offers the flow control names that opening a port accepts (gh #424)", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(mockProfiles);
    const { userEvent } = await import("@testing-library/user-event");
    render(<ProfileManager {...defaultProps} />);
    await userEvent.click((await screen.findAllByRole("button", { name: "Edit" }))[0]);
    const select = await screen.findByLabelText<HTMLSelectElement>("Flow Control");
    expect([...select.options].map((o) => o.value)).toEqual(["none", "hardware", "software"]);
  });

  it("moves focus to No, not Yes, when a delete asks to confirm", async () => {
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValue(mockProfiles);
    const { userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<ProfileManager {...defaultProps} />);
    await user.click((await screen.findAllByRole("button", { name: "Delete" }))[0]);
    expect(screen.getByRole("button", { name: "No" })).toHaveFocus();
    expect(invoke).not.toHaveBeenCalledWith("profile_delete", expect.anything());
  });

  it("calls onClose when overlay is clicked", async () => {
    render(<ProfileManager {...defaultProps} />);
    // The overlay is the outer div — click it
    const overlay = screen.getByTestId("profile-manager").parentElement!;
    overlay.click();
    expect(defaultProps.onClose).toHaveBeenCalled();
  });
});
