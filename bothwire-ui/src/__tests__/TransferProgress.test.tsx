import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import TransferProgress from "../components/TransferProgress";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

// Mock listen to capture the callback so we can simulate events
let transferProgressCallback: ((event: { payload: unknown }) => void) | null =
  null;

vi.mocked(listen).mockImplementation(async (eventName, callback) => {
  if (eventName === "transfer-progress") {
    transferProgressCallback = callback as (event: {
      payload: unknown;
    }) => void;
  }
  return () => {};
});

describe("TransferProgress", () => {
  beforeEach(() => {
    transferProgressCallback = null;
    vi.clearAllMocks();
  });

  it("renders nothing when no transfer is active", () => {
    const { container } = render(<TransferProgress />);
    expect(container.querySelector('[data-testid="transfer-progress"]')).toBeNull();
  });

  it("shows progress overlay when transfer starts", async () => {
    render(<TransferProgress />);

    // Simulate a transfer-progress event
    if (transferProgressCallback) {
      transferProgressCallback({
        payload: {
          protocol: "xmodem",
          direction: "send",
          state: { status: "InProgress" },
          bytes_transferred: 512,
          total_bytes: 1024,
          block_number: 4,
          total_blocks: 8,
          file_name: "test.bin",
        },
      });
    }

    // Wait for re-render
    await vi.waitFor(() => {
      expect(screen.getByTestId("transfer-progress")).toBeDefined();
    });

    expect(screen.getByText("XMODEM Send")).toBeDefined();
    expect(screen.getByText("test.bin")).toBeDefined();
    expect(screen.getByText("Block 4 / 8")).toBeDefined();
  });

  it("shows cancel button during active transfer", async () => {
    render(<TransferProgress />);

    if (transferProgressCallback) {
      transferProgressCallback({
        payload: {
          protocol: "ymodem",
          direction: "receive",
          state: { status: "InProgress" },
          bytes_transferred: 0,
          total_bytes: null,
          block_number: 0,
          total_blocks: null,
          file_name: null,
        },
      });
    }

    await vi.waitFor(() => {
      expect(screen.getByTestId("transfer-cancel")).toBeDefined();
    });

    // Click cancel
    fireEvent.click(screen.getByTestId("transfer-cancel"));
    expect(invoke).toHaveBeenCalledWith("transfer_cancel");
  });

  it("shows progress bar with correct percentage", async () => {
    render(<TransferProgress />);

    if (transferProgressCallback) {
      transferProgressCallback({
        payload: {
          protocol: "zmodem",
          direction: "send",
          state: { status: "InProgress" },
          bytes_transferred: 750,
          total_bytes: 1000,
          block_number: 0,
          total_blocks: null,
          file_name: "data.bin",
        },
      });
    }

    await vi.waitFor(() => {
      const progressBar = screen.getByRole("progressbar");
      expect(progressBar).toBeDefined();
      expect(progressBar.getAttribute("aria-valuenow")).toBe("75");
    });
  });

  it("displays formatted bytes correctly", async () => {
    render(<TransferProgress />);

    if (transferProgressCallback) {
      transferProgressCallback({
        payload: {
          protocol: "xmodem",
          direction: "send",
          state: { status: "InProgress" },
          bytes_transferred: 2048,
          total_bytes: 4096,
          block_number: 2,
          total_blocks: 4,
          file_name: "test.bin",
        },
      });
    }

    await vi.waitFor(() => {
      expect(screen.getByText("2.0 KB")).toBeDefined();
    });
  });

  it("shows error message on failure", async () => {
    render(<TransferProgress />);

    if (transferProgressCallback) {
      transferProgressCallback({
        payload: {
          protocol: "xmodem",
          direction: "send",
          state: { status: "Failed", message: "Timeout: waiting for NAK" },
          bytes_transferred: 128,
          total_bytes: 1024,
          block_number: 1,
          total_blocks: 8,
          file_name: "test.bin",
        },
      });
    }

    await vi.waitFor(() => {
      expect(screen.getByText("Timeout: waiting for NAK")).toBeDefined();
    });
  });

  // ── Cancelled is its own outcome (gh #279) ────────────────────────────────
  //
  // `isCancelled` was computed beside isActive/isComplete/isFailed and never
  // read, so cancelling left the dialog showing whatever the fall-through
  // branch happened to be — a stalled bar with no explanation.

  describe("cancelled transfers", () => {
    const emit = (status: string, extra: Record<string, unknown> = {}) =>
      transferProgressCallback?.({
        payload: {
          protocol: "xmodem",
          direction: "send",
          state: { status, ...extra },
          bytes_transferred: 512,
          total_bytes: 4096,
          block_number: 4,
          total_blocks: 32,
          file_name: "test.bin",
        },
      });

    it("says it was cancelled, and how far it got", async () => {
      render(<TransferProgress />);
      emit("Cancelled");
      await vi.waitFor(() =>
        expect(screen.getByTestId("transfer-cancelled-message")).toBeDefined()
      );
      // The byte count is the useful part: "did any of it land?"
      expect(screen.getByTestId("transfer-cancelled-message").textContent).toContain("512");
    });

    it("does not present a cancellation as a failure", async () => {
      render(<TransferProgress />);
      emit("Cancelled");
      await vi.waitFor(() =>
        expect(screen.getByTestId("transfer-cancelled-icon")).toBeDefined()
      );
      // "You stopped this" and "this went wrong" are different things to be
      // told, and the error styling says the second.
      expect(screen.queryByTestId("transfer-error-message")).toBeNull();
    });

    it("still lets the dialog be dismissed", async () => {
      // The close button keys off "finished", and a cancelled transfer is
      // finished — otherwise the overlay is stuck on screen.
      render(<TransferProgress />);
      emit("Cancelled");
      await vi.waitFor(() => expect(screen.getByTestId("transfer-progress")).toBeDefined());
      fireEvent.click(screen.getByLabelText("Close"));
      await vi.waitFor(() =>
        expect(screen.queryByTestId("transfer-progress")).toBeNull()
      );
    });

    it("keeps the failed path distinct", async () => {
      render(<TransferProgress />);
      emit("Failed", { message: "timeout waiting for ACK" });
      await vi.waitFor(() =>
        expect(screen.getByTestId("transfer-error-message")).toBeDefined()
      );
      expect(screen.queryByTestId("transfer-cancelled-message")).toBeNull();
    });
  });
});
