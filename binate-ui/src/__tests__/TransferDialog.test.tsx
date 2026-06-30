import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import TransferDialog from "../components/TransferDialog";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";

describe("TransferDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders nothing when closed", () => {
    const { container } = render(
      <TransferDialog open={false} onClose={() => {}} />
    );
    expect(container.querySelector('[data-testid="transfer-dialog"]')).toBeNull();
  });

  it("disables Start until a file is chosen", () => {
    render(<TransferDialog open={true} onClose={() => {}} />);
    expect(screen.getByTestId("transfer-start")).toBeDisabled();
  });

  it("starts a send transfer with the selected protocol + file", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/firmware.bin");
    const onClose = vi.fn();
    render(<TransferDialog open={true} onClose={onClose} />);

    // Pick YMODEM.
    fireEvent.change(screen.getByTestId("transfer-protocol"), {
      target: { value: "ymodem" },
    });

    // Choose a file.
    fireEvent.click(screen.getByTestId("transfer-choose-path"));
    await waitFor(() => {
      expect(screen.getByTestId("transfer-path")).toHaveTextContent(
        "/tmp/firmware.bin"
      );
    });

    // Start.
    fireEvent.click(screen.getByTestId("transfer-start"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("transfer_start", {
        protocol: "ymodem",
        direction: "send",
        path: "/tmp/firmware.bin",
      });
    });
    expect(onClose).toHaveBeenCalled();
  });

  it("uses a directory picker for receive and passes direction=receive", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/incoming");
    render(<TransferDialog open={true} onClose={() => {}} />);

    fireEvent.click(screen.getByTestId("transfer-direction-receive"));
    fireEvent.click(screen.getByTestId("transfer-choose-path"));

    await waitFor(() => {
      expect(openDialog).toHaveBeenCalledWith(
        expect.objectContaining({ directory: true })
      );
    });

    fireEvent.click(screen.getByTestId("transfer-start"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("transfer_start", {
        protocol: "xmodem",
        direction: "receive",
        path: "/tmp/incoming",
      });
    });
  });

  it("surfaces backend errors instead of closing", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/firmware.bin");
    vi.mocked(invoke).mockRejectedValueOnce("File transfer requires a serial session");
    const onClose = vi.fn();
    render(<TransferDialog open={true} onClose={onClose} />);

    fireEvent.click(screen.getByTestId("transfer-choose-path"));
    await waitFor(() =>
      expect(screen.getByTestId("transfer-path")).toBeInTheDocument()
    );
    fireEvent.click(screen.getByTestId("transfer-start"));

    await waitFor(() => {
      expect(screen.getByTestId("transfer-error")).toHaveTextContent(
        "File transfer requires a serial session"
      );
    });
    expect(onClose).not.toHaveBeenCalled();
  });
});
