import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import ExternalSessionControls from "../components/ExternalSessionControls";
import type { SessionInfo } from "../components/Sidebar";

const session = (over: Partial<SessionInfo> = {}): SessionInfo => ({
  id: "9f1c8f8e-0000-4000-8000-000000000001",
  sessionType: "serial",
  portName: "/dev/ttyUSB0",
  baudRate: 0,
  connected: true,
  external: true,
  externalHost: "direct",
  externalPid: 4242,
  ...over,
});

const arm = () => fireEvent.click(screen.getByTestId("external-take-control"));

describe("ExternalSessionControls (gh #220)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(invoke).mockResolvedValue({ ok: true } as never);
  });

  /**
   * The default matters most: a monitoring view must not be able to put bytes
   * on someone else's device by accident.
   */
  it("is read-only until control is taken", () => {
    render(<ExternalSessionControls session={session()} />);
    expect(screen.getByTestId("external-take-control")).toBeInTheDocument();
    expect(screen.queryByTestId("external-send-input")).not.toBeInTheDocument();
    expect(screen.queryByTestId("external-end-session")).not.toBeInTheDocument();
  });

  it("sends text once armed, and clears the box on success", async () => {
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.change(screen.getByTestId("external-send-input"), { target: { value: "AT" } });
    fireEvent.click(screen.getByTestId("external-send"));

    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_session_send", {
        sessionId: session().id,
        data: "AT",
        hex: false,
      })
    );
    await waitFor(() => expect(screen.getByTestId("external-send-input")).toHaveValue(""));
  });

  it("sends hex when asked", async () => {
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.click(screen.getByTestId("external-send-hex"));
    fireEvent.change(screen.getByTestId("external-send-input"), { target: { value: "41 54" } });
    fireEvent.click(screen.getByTestId("external-send"));

    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_session_send", {
        sessionId: session().id,
        data: "41 54",
        hex: true,
      })
    );
  });

  /**
   * Interleaving bytes with a running script is the failure mode worth a
   * speed bump — the run's own sequence is invisible from this pane.
   */
  it("requires a second click to write into a session with a live script run", async () => {
    render(<ExternalSessionControls session={session({ runActive: true })} />);
    arm();
    expect(screen.getByTestId("external-run-active")).toBeInTheDocument();

    fireEvent.change(screen.getByTestId("external-send-input"), { target: { value: "AT" } });
    fireEvent.click(screen.getByTestId("external-send"));
    expect(invoke).not.toHaveBeenCalledWith("external_session_send", expect.anything());

    fireEvent.click(screen.getByTestId("external-send"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_session_send", expect.anything())
    );
  });

  it("surfaces the session's own refusal verbatim", async () => {
    vi.mocked(invoke).mockResolvedValue({ ok: false, error: "No serial connection" } as never);
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.change(screen.getByTestId("external-send-input"), { target: { value: "AT" } });
    fireEvent.click(screen.getByTestId("external-send"));

    await waitFor(() =>
      expect(screen.getByTestId("external-controls-error")).toHaveTextContent(
        "No serial connection"
      )
    );
  });

  it("sends a break", async () => {
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.click(screen.getByTestId("external-break"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_session_break", { sessionId: session().id })
    );
  });

  /** Ending someone else's session takes two deliberate clicks, never one. */
  it("confirms before ending the session", async () => {
    render(<ExternalSessionControls session={session()} />);
    arm();

    fireEvent.click(screen.getByTestId("external-end-session"));
    expect(invoke).not.toHaveBeenCalledWith("external_session_shutdown", expect.anything());

    fireEvent.click(screen.getByTestId("external-end-confirm"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("external_session_shutdown", {
        sessionId: session().id,
      })
    );
  });

  it("lets the user back out of ending it", () => {
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.click(screen.getByTestId("external-end-session"));
    fireEvent.click(screen.getByTestId("external-end-cancel"));
    expect(screen.getByTestId("external-end-session")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("external_session_shutdown", expect.anything());
  });

  it("returns to read-only when control is released", () => {
    render(<ExternalSessionControls session={session()} />);
    arm();
    fireEvent.click(screen.getByTestId("external-release-control"));
    expect(screen.getByTestId("external-take-control")).toBeInTheDocument();
    expect(screen.queryByTestId("external-send-input")).not.toBeInTheDocument();
  });
});
