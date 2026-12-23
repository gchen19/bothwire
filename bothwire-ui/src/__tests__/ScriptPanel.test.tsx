import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import ScriptPanel from "../components/ScriptPanel";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";

type EventCallback = (event: { payload: unknown }) => void;
const eventCallbacks = new Map<string, EventCallback>();

vi.mocked(listen).mockImplementation(async (name, cb) => {
  eventCallbacks.set(name, cb as EventCallback);
  return () => {
    eventCallbacks.delete(name);
  };
});

function emitEvent(name: string, payload: unknown) {
  const cb = eventCallbacks.get(name);
  if (cb) cb({ payload });
}

function setInvokeMock(
  handler: (cmd: string, args?: Record<string, unknown>) => unknown,
) {
  vi.mocked(invoke).mockImplementation((cmd, args) => {
    const out = handler(cmd, args as Record<string, unknown> | undefined);
    return Promise.resolve(out ?? null);
  });
}

/**
 * Open the script header's `⋯` menu (gh #239). Log housekeeping — save, copy,
 * clear, log position, show/hide, auto-scroll — moved there when the header's
 * eleven icon-only buttons were cut to five labelled actions plus a menu.
 * Idempotent, so a test may call it without tracking whether it is already open.
 */
function openScriptOverflow() {
  if (screen.queryByTestId("script-overflow-panel")) return;
  fireEvent.click(screen.getByTestId("script-overflow"));
}

describe("ScriptPanel", () => {
  beforeEach(() => {
    eventCallbacks.clear();
    vi.clearAllMocks();
    // Layout prefs persist to localStorage; reset between tests so one test's
    // UI toggle doesn't leak into the next.
    localStorage.clear();
    vi.mocked(listen).mockImplementation(async (name, cb) => {
      eventCallbacks.set(name, cb as EventCallback);
      return () => {
        eventCallbacks.delete(name);
      };
    });
  });

  it("renders the panel container, toolbar, and placeholder", () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    expect(screen.getByTestId("script-panel")).toBeInTheDocument();
    expect(screen.getByTestId("script-toolbar")).toBeInTheDocument();
    expect(screen.getByText("Open a script to edit")).toBeInTheDocument();
  });

  it("starts with Run + Stop disabled, state indicator idle", () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    const runBtn = screen.getByTestId("script-run-btn") as HTMLButtonElement;
    const stopBtn = screen.getByTestId("script-stop-btn") as HTMLButtonElement;
    expect(runBtn).toBeDisabled();
    expect(stopBtn).toBeDisabled();
    expect(
      screen.getByTestId("script-state-indicator").getAttribute("data-state"),
    ).toBe("idle");
  });

  it("after opening a script: source renders, Run becomes enabled", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") return "print('hello')\n";
      return null;
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));

    const editor = await screen.findByTestId("script-editor");
    expect(editor.textContent).toContain("print('hello')");
    const runBtn = screen.getByTestId("script-run-btn") as HTMLButtonElement;
    expect(runBtn).not.toBeDisabled();
  });

  it("renders highlighted spans for keywords, builtins, strings", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/demo.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") {
        return "def run():\n    print('hi')  # note\n";
      }
      return null;
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));

    const editor = await screen.findByTestId("script-editor");
    expect(editor.querySelector("span.py-keyword")?.textContent).toBe("def");
    expect(editor.querySelector("span.py-builtin")?.textContent).toBe("print");
    expect(editor.querySelector("span.py-string")?.textContent).toBe("'hi'");
    expect(editor.querySelector("span.py-comment")?.textContent).toBe("# note");
  });

  it("renders a line-number gutter matching the source line count", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/demo.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") return "a = 1\nb = 2\nc = 3\n";
      return null;
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));

    const wrap = await screen.findByTestId("script-editor-wrap");
    const gutter = wrap.querySelector(".script-panel-editor-gutter");
    expect(gutter).not.toBeNull();
    const lines = gutter!.querySelectorAll(".gutter-line");
    expect(lines.length).toBe(3);
    expect(lines[0].textContent).toBe("1");
    expect(lines[2].textContent).toBe("3");
  });

  it("Run invokes script_run with the chosen path and flips state to running", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "script_read_file") return Promise.resolve("print('x')");
      if (cmd === "script_run") return Promise.resolve("run-42");
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");

    fireEvent.click(screen.getByTestId("script-run-btn"));

    await vi.waitFor(() => {
      const runCall = calls.find((c) => c.cmd === "script_run");
      expect(runCall).toBeDefined();
      expect((runCall!.args as { path: string }).path).toBe("/tmp/hello.py");
    });

    await vi.waitFor(() => {
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running");
    });

    expect(
      (screen.getByTestId("script-run-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("script-stop-btn") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("streams script-log events into the log pane, one line per event", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("print('x')");
      if (cmd === "script_run") return Promise.resolve("run-99");
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-log", {
      runId: "run-99",
      level: "stdout",
      text: "hello world",
      tsMs: 1,
    });
    emitEvent("script-log", {
      runId: "run-99",
      level: "stderr",
      text: "oh no",
      tsMs: 2,
    });
    emitEvent("script-log", {
      runId: "run-99",
      level: "pass",
      text: "Passed (5 ms)",
      tsMs: 3,
    });

    const line0 = await screen.findByTestId("script-log-line-0");
    expect(line0.textContent).toContain("hello world");
    expect(line0.className).toContain("level-stdout");

    const line1 = screen.getByTestId("script-log-line-1");
    expect(line1.className).toContain("level-stderr");
    expect(line1.textContent).toContain("oh no");

    const line2 = screen.getByTestId("script-log-line-2");
    expect(line2.className).toContain("level-pass");
  });

  it("ignores script-log events from a different run_id", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-A");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-log", {
      runId: "run-DIFFERENT",
      level: "stdout",
      text: "should not appear",
      tsMs: 1,
    });

    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByTestId("script-log-line-0")).toBeNull();
  });

  it("script-state finished event clears runId and re-enables Run", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-Z");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-state", {
      runId: "run-Z",
      state: "finished",
      exitCode: 0,
      durationMs: 42,
    });

    await vi.waitFor(() => {
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("finished");
    });
    expect(
      (screen.getByTestId("script-run-btn") as HTMLButtonElement).disabled,
    ).toBe(false);
    expect(
      (screen.getByTestId("script-stop-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("Stop invokes script_stop with the active runId", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-STOP");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    fireEvent.click(screen.getByTestId("script-stop-btn"));

    await vi.waitFor(() => {
      const stopCall = calls.find((c) => c.cmd === "script_stop");
      expect(stopCall).toBeDefined();
      expect((stopCall!.args as { runId: string }).runId).toBe("run-STOP");
    });
  });

  it("Clear empties the log and disables log-action buttons", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-C");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-log", {
      runId: "run-C",
      level: "info",
      text: "hello",
      tsMs: 1,
    });
    await screen.findByTestId("script-log-line-0");

    openScriptOverflow();
    fireEvent.click(screen.getByTestId("script-clear-log-btn"));

    expect(screen.queryByTestId("script-log-line-0")).toBeNull();
    expect(
      (screen.getByTestId("script-clear-log-btn") as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("script-copy-log-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("autoscroll toggle is controlled by checkbox", () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    openScriptOverflow();
    const cb = screen.getByTestId(
      "script-autoscroll-toggle",
    ) as HTMLInputElement;
    expect(cb.checked).toBe(true);
    fireEvent.click(cb);
    expect(cb.checked).toBe(false);
  });

  it("layout toggle cycles log position between bottom and right", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/demo.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") return "x = 1\n";
      return null;
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");

    const main = screen.getByTestId("script-main");
    expect(main.getAttribute("data-log-position")).toBe("bottom");

    openScriptOverflow();
    fireEvent.click(screen.getByTestId("script-layout-toggle"));
    expect(
      screen.getByTestId("script-main").getAttribute("data-log-position"),
    ).toBe("right");

    fireEvent.click(screen.getByTestId("script-layout-toggle"));
    expect(
      screen.getByTestId("script-main").getAttribute("data-log-position"),
    ).toBe("bottom");
  });

  it("log toggle hides and restores the log pane, disabling layout toggle", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/demo.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") return "";
      return null;
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    expect(screen.getByTestId("script-log")).toBeInTheDocument();

    openScriptOverflow();
    fireEvent.click(screen.getByTestId("script-log-toggle"));
    expect(screen.queryByTestId("script-log")).toBeNull();
    expect(
      (screen.getByTestId("script-layout-toggle") as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.click(screen.getByTestId("script-log-toggle"));
    expect(screen.getByTestId("script-log")).toBeInTheDocument();
    expect(
      (screen.getByTestId("script-layout-toggle") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("layout prefs persist across mount via localStorage", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/demo.py");
    setInvokeMock((cmd) => {
      if (cmd === "script_read_file") return "";
      return null;
    });
    const { unmount } = render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");

    openScriptOverflow();
    fireEvent.click(screen.getByTestId("script-layout-toggle"));
    fireEvent.click(screen.getByTestId("script-log-toggle"));
    unmount();

    vi.mocked(open).mockResolvedValueOnce("/tmp/demo2.py");
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");

    const main = screen.getByTestId("script-main");
    expect(main.getAttribute("data-log-position")).toBe("right");
    expect(main.getAttribute("data-log-collapsed")).toBe("true");
  });

  it("renders the batch sidebar by default and can toggle it off", () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    expect(screen.getByTestId("batch-list")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("script-sidebar-toggle"));
    expect(screen.queryByTestId("batch-list")).toBeNull();
  });

  it("⌘L keyboard shortcut clears the log", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-K");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-log", {
      runId: "run-K",
      level: "info",
      text: "line",
      tsMs: 1,
    });
    await screen.findByTestId("script-log-line-0");

    fireEvent.keyDown(window, { key: "l", metaKey: true });
    expect(screen.queryByTestId("script-log-line-0")).toBeNull();
  });

  it("⌘R keyboard shortcut runs the open script", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-X");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");

    fireEvent.keyDown(window, { key: "r", metaKey: true });
    await vi.waitFor(() =>
      expect(calls).toContain("script_run"),
    );
  });

  it("script-state paused shows a breakpoint banner with Continue button", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-bp");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-state", {
      runId: "run-bp",
      state: "paused",
      breakpointMessage: "Check device state",
    });

    const banner = await screen.findByTestId("script-breakpoint-banner");
    expect(banner.textContent).toContain("Check device state");
    expect(banner.textContent).toContain("Paused at breakpoint");
    expect(
      screen.getByTestId("script-state-indicator").getAttribute("data-state"),
    ).toBe("paused");

    fireEvent.click(screen.getByTestId("script-continue-btn"));
    await vi.waitFor(() =>
      expect(calls).toContain("script_continue"),
    );

    emitEvent("script-state", { runId: "run-bp", state: "running" });
    await vi.waitFor(() =>
      expect(screen.queryByTestId("script-breakpoint-banner")).toBeNull(),
    );
  });

  it("Run and Stop both stay disabled/enabled correctly while paused", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-P");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("script-state", {
      runId: "run-P",
      state: "paused",
      breakpointMessage: "x",
    });

    await screen.findByTestId("script-breakpoint-banner");
    expect(
      (screen.getByTestId("script-run-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("script-stop-btn") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("batch-finished event populates the progress summary strip", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/scripts");
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "script_list_folder") {
        return Promise.resolve([
          {
            relativePath: "a.py",
            absolutePath: "/tmp/scripts/a.py",
            sizeBytes: 1,
            modifiedMs: 1,
          },
        ]);
      }
      if (cmd === "script_batch_run") return Promise.resolve("batch-1");
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("batch-folder-btn"));
    await screen.findByTestId("batch-row-0");
    fireEvent.click(screen.getByTestId("batch-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("batch-progress", {
      runId: "batch-1",
      index: 0,
      total: 1,
      file: "/tmp/scripts/a.py",
      status: "passed",
      exitCode: 0,
      durationMs: 5,
    });
    emitEvent("batch-finished", {
      runId: "batch-1",
      passed: 1,
      failed: 0,
      totalRan: 1,
    });

    const summary = await screen.findByTestId("batch-progress-summary");
    expect(summary.textContent).toContain("Batch finished");
    expect(summary.textContent).toContain("1 passed");
  });

  it("Pause button invokes script_pause while running", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-pa");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    const pauseBtn = screen.getByTestId("script-pause-btn") as HTMLButtonElement;
    expect(pauseBtn.disabled).toBe(false);
    fireEvent.click(pauseBtn);
    await vi.waitFor(() => expect(calls).toContain("script_pause"));
  });

  it("Pause button is disabled while idle and Step is disabled while running", () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    const pauseBtn = screen.getByTestId("script-pause-btn") as HTMLButtonElement;
    const stepBtn = screen.getByTestId("script-step-btn") as HTMLButtonElement;
    expect(pauseBtn.disabled).toBe(true);
    expect(stepBtn.disabled).toBe(true);
  });

  it("Manual pause shows a paused banner whose Continue invokes script_resume", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-mp");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    // Manual pause — no breakpointMessage in the event payload.
    emitEvent("script-state", { runId: "run-mp", state: "paused" });

    const banner = await screen.findByTestId("script-breakpoint-banner");
    expect(banner.textContent).toContain("Paused.");
    expect(banner.textContent).not.toContain("breakpoint");

    // The toolbar Pause button should have flipped to Resume.
    expect(screen.queryByTestId("script-pause-btn")).toBeNull();
    expect(screen.getByTestId("script-resume-btn")).toBeInTheDocument();

    // Clicking Continue in the banner should call script_resume (manual pause
    // releases the step gate, not the breakpoint gate).
    fireEvent.click(screen.getByTestId("script-continue-btn"));
    await vi.waitFor(() => expect(calls).toContain("script_resume"));
    expect(calls).not.toContain("script_continue");
  });

  it("Step button invokes script_step while paused", async () => {
    vi.mocked(open).mockResolvedValueOnce("/tmp/hello.py");
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation((cmd) => {
      calls.push(cmd);
      if (cmd === "script_read_file") return Promise.resolve("");
      if (cmd === "script_run") return Promise.resolve("run-st");
      return Promise.resolve(null);
    });
    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("script-open-placeholder-btn"));
    await screen.findByTestId("script-editor");
    fireEvent.click(screen.getByTestId("script-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );
    emitEvent("script-state", { runId: "run-st", state: "paused" });
    await screen.findByTestId("script-breakpoint-banner");

    const stepBtn = screen.getByTestId("script-step-btn") as HTMLButtonElement;
    expect(stepBtn.disabled).toBe(false);
    fireEvent.click(stepBtn);
    await vi.waitFor(() => expect(calls).toContain("script_step"));
  });

  it("Save Report button appears after batch-finished and invokes save_batch_report with the right payload", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/scripts");
    vi.mocked(saveDialog).mockResolvedValueOnce("/tmp/batch-report.txt");
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "script_list_folder") {
        return Promise.resolve([
          {
            relativePath: "a.py",
            absolutePath: "/tmp/scripts/a.py",
            sizeBytes: 1,
            modifiedMs: 1,
          },
          {
            relativePath: "b.py",
            absolutePath: "/tmp/scripts/b.py",
            sizeBytes: 1,
            modifiedMs: 1,
          },
        ]);
      }
      if (cmd === "script_batch_run") return Promise.resolve("batch-R");
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("batch-folder-btn"));
    await screen.findByTestId("batch-row-0");
    fireEvent.click(screen.getByTestId("batch-run-btn"));
    await vi.waitFor(() =>
      expect(
        screen.getByTestId("script-state-indicator").getAttribute("data-state"),
      ).toBe("running"),
    );

    emitEvent("batch-progress", {
      runId: "batch-R",
      index: 0,
      total: 2,
      file: "/tmp/scripts/a.py",
      status: "passed",
      exitCode: 0,
      durationMs: 1200,
    });
    emitEvent("batch-progress", {
      runId: "batch-R",
      index: 1,
      total: 2,
      file: "/tmp/scripts/b.py",
      status: "failed",
      exitCode: 1,
      durationMs: 500,
    });
    emitEvent("batch-finished", {
      runId: "batch-R",
      passed: 1,
      failed: 1,
      totalRan: 2,
    });

    const saveBtn = await screen.findByTestId("batch-save-report-btn");
    fireEvent.click(saveBtn);

    await vi.waitFor(() => {
      const call = calls.find((c) => c.cmd === "save_batch_report");
      expect(call).toBeDefined();
      expect(call!.args?.path).toBe("/tmp/batch-report.txt");
      expect(call!.args?.includeHtml).toBe(true);
      const summary = call!.args?.summary as Record<string, unknown>;
      expect(summary.passed).toBe(1);
      expect(summary.failed).toBe(1);
      expect(summary.totalRan).toBe(2);
      expect(summary.folderPath).toBe("/tmp/scripts");
      expect(summary.durationMs).toBe(1700);
      expect(typeof summary.finishedAt).toBe("string");
      const rows = call!.args?.rows as Array<Record<string, unknown>>;
      expect(rows.length).toBe(2);
      expect(rows[0].file).toBe("a.py");
      expect(rows[0].status).toBe("passed");
      expect(rows[0].exitCode).toBe(0);
      expect(rows[1].status).toBe("failed");
      expect(rows[1].exitCode).toBe(1);
    });
  });

  it("Save Report button is not rendered until a batch finishes", async () => {
    setInvokeMock(() => null);
    render(<ScriptPanel />);
    // With no batch run, the button should not appear.
    expect(screen.queryByTestId("batch-save-report-btn")).toBeNull();
  });

  it("seeds batch folder + options from persisted settings on mount", async () => {
    vi.mocked(invoke).mockImplementation((cmd) => {
      if (cmd === "get_settings") {
        return Promise.resolve({
          batch_folder_path: "/home/dev/scripts",
          batch_stop_on_failure: false,
          batch_delay_sec: 3,
        });
      }
      if (cmd === "script_list_folder") {
        return Promise.resolve([
          {
            relativePath: "a.py",
            absolutePath: "/home/dev/scripts/a.py",
            sizeBytes: 1,
            modifiedMs: 1,
          },
        ]);
      }
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    // Folder scan happens after get_settings resolves; the row appears
    // when the scanFolder invoke returns.
    await screen.findByTestId("batch-row-0");
    // Open the options popover so the inputs are in the DOM.
    fireEvent.click(screen.getByTestId("batch-options-btn"));
    const stopOnFailure = await screen.findByTestId(
      "batch-option-stop-on-failure",
    );
    const delay = screen.getByTestId("batch-option-delay") as HTMLInputElement;
    expect((stopOnFailure as HTMLInputElement).checked).toBe(false);
    expect(delay.value).toBe("3");
  });

  it("persists batch folder change via update_batch_config", async () => {
    vi.mocked(openDialog).mockResolvedValueOnce("/tmp/scripts");
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      if (cmd === "script_list_folder") {
        return Promise.resolve([
          {
            relativePath: "a.py",
            absolutePath: "/tmp/scripts/a.py",
            sizeBytes: 1,
            modifiedMs: 1,
          },
        ]);
      }
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("batch-folder-btn"));
    await screen.findByTestId("batch-row-0");

    await vi.waitFor(() => {
      const call = calls.find((c) => c.cmd === "update_batch_config");
      expect(call).toBeDefined();
      expect(call!.args?.folderPath).toBe("/tmp/scripts");
      expect(call!.args?.stopOnFailure).toBe(true);
      expect(call!.args?.delaySec).toBe(0);
    });
  });

  it("persists batch option changes via update_batch_config", async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
    vi.mocked(invoke).mockImplementation((cmd, args) => {
      calls.push({ cmd, args: args as Record<string, unknown> | undefined });
      return Promise.resolve(null);
    });

    render(<ScriptPanel />);
    fireEvent.click(screen.getByTestId("batch-options-btn"));
    const delay = (await screen.findByTestId(
      "batch-option-delay",
    )) as HTMLInputElement;
    fireEvent.change(delay, { target: { value: "7" } });

    await vi.waitFor(() => {
      const call = calls.find(
        (c) => c.cmd === "update_batch_config" && c.args?.delaySec === 7,
      );
      expect(call).toBeDefined();
      expect(call!.args?.folderPath).toBeNull();
      expect(call!.args?.stopOnFailure).toBe(true);
    });
  });
});
