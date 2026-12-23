import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, render, screen, fireEvent } from "@testing-library/react";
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

  // ── What the app says at the end (gh #412) ────────────────────────────────

  describe("endings that need a word", () => {
    const emit = (payload: Record<string, unknown>) =>
      act(() =>
        transferProgressCallback?.({
          payload: {
            protocol: "ymodem",
            direction: "send",
            bytes_transferred: 5000,
            total_bytes: 5000,
            block_number: 0,
            total_blocks: null,
            file_name: "firmware.bin",
            more_files: false,
            ...payload,
          },
        }),
      );
    const received = { direction: "receive", state: { status: "Complete" }, file_name: "a.log" };

    beforeEach(() => {
      vi.useFakeTimers();
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    it("tells a send that was not confirmed from a failed one, and keeps it on screen", () => {
      render(<TransferProgress />);
      emit({ state: { status: "Unconfirmed" } });
      const message = screen.getByTestId("transfer-unconfirmed-message");
      expect(message).toHaveTextContent("Sent, not confirmed by the device");
      expect(message).toHaveTextContent("The device accepted every block but did not confirm the end.");
      expect(message.style.color).toBe("var(--warn)");
      const bar = screen.getByRole("progressbar").firstElementChild as HTMLElement;
      expect(bar.style.background).toBe("var(--warn)");
      expect(screen.getByTestId("transfer-unconfirmed-icon")).toBeInTheDocument();
      expect(screen.queryByTestId("transfer-error-message")).toBeNull();
      expect(screen.queryByTestId("transfer-cancel")).toBeNull();

      act(() => vi.advanceTimersByTime(60_000));
      fireEvent.click(screen.getByLabelText("Close"));
      expect(screen.queryByTestId("transfer-progress")).toBeNull();
    });

    it("says that the device had more files, and keeps it on screen", () => {
      render(<TransferProgress />);
      emit({ ...received, more_files: true });
      act(() => vi.advanceTimersByTime(60_000));
      expect(screen.getByTestId("transfer-more-files")).toHaveTextContent(
        "The device offered more files. Only the first was saved.",
      );
    });

    it("says nothing of other files after one, and goes away", () => {
      render(<TransferProgress />);
      emit(received);
      expect(screen.getByTestId("transfer-progress")).toBeInTheDocument();
      expect(screen.queryByTestId("transfer-more-files")).toBeNull();
      act(() => vi.advanceTimersByTime(3000));
      expect(screen.queryByTestId("transfer-progress")).toBeNull();
    });

    it("tells a screen reader how it ended", () => {
      render(<TransferProgress />);
      emit({ state: { status: "InProgress" } });
      expect(screen.getByRole("progressbar", { name: "YMODEM Send" })).toBeInTheDocument();
      // A reader announces only what changes in an element that is there already.
      const status = screen.getByRole("status");
      expect(status).toBeEmptyDOMElement();
      emit({ state: { status: "Unconfirmed" } });
      expect(status).toHaveTextContent("Sent, not confirmed by the device");
      emit({ state: { status: "Failed", message: "Timeout" } });
      expect(status).toHaveTextContent("Timeout");
      emit({ ...received, more_files: true });
      expect(status).toHaveTextContent("Only the first was saved.");
      emit({ state: { status: "Cancelled" } });
      expect(status).toHaveTextContent("Cancelled after");
    });

    it("does not count the bytes of a cancelled receive", () => {
      render(<TransferProgress />);
      emit({ ...received, state: { status: "Cancelled" }, bytes_transferred: 0, total_bytes: null });
      expect(screen.getByTestId("transfer-cancelled-message")).toHaveTextContent(
        /^Cancelled\. Nothing was saved\.$/,
      );
    });

    it("shows how far a cancelled send got", () => {
      render(<TransferProgress />);
      emit({ state: { status: "Cancelled" }, bytes_transferred: 1280 });
      expect(screen.getByText("Cancelled after 1.3 KB")).toBeInTheDocument();
      expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "26");
    });
  });
});
