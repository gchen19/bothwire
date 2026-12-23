import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import useSerialControls from "../hooks/useSerialControls";
import type { AppSettings } from "../components/SettingsPanel";

// The global setup mock resolves invoke() to []. Override per-test so
// get_settings returns a real settings object.
const mockInvoke = vi.mocked(invoke);

// `vi.mock` is hoisted above every declaration in the file, so the dialog spy has
// to be created with `vi.hoisted` to exist when the factory runs. It is mocked at
// module scope because `handleLogToggle` reaches the plugin through a dynamic
// `import()` (gh #265).
const { mockSave } = vi.hoisted(() => ({ mockSave: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: mockSave, open: vi.fn() }));

const baseSettings: AppSettings = {
  font_size: 18,
  font_family: "Fira Code",
  line_ending: "lf_to_crlf",
  local_echo: true,
  echo_tx_gray: false,
  scrollback: 5000,
  theme: "dark",
  language: "en",
  sidebar_mode: "expanded",
  sidebar_width: 220,
  layout: "sidebar",
  show_hex_view: false,
  show_decoder: false,
  show_script: false,
  // Added by gh #230 (activity panel) and gh #238 (persisted pane sizes). This
  // fixture drifted from AppSettings the moment those landed, and nothing
  // noticed — test files were excluded from tsc. Exactly the gh #249 case.
  show_activity: false,
  terminal_pane_width: 640,
  script_panel_height: 260,
  default_baud: 115200,
  default_data_bits: 8,
  default_stop_bits: 1,
  default_parity: "none",
  default_flow_control: "none",
  hex_color_rules: [],
  keybindings: {},
};

function makeTermRef() {
  return { current: { options: {} as Record<string, unknown> } } as any;
}

/** The hook for one session, "s1", with its terminal faked by `termRef`. */
const useControlsFor = (termRef: any) =>
  useSerialControls({
    sessionId: "s1",
    writeln: (_id, text) => termRef.current.writeln(text),
    setFontSize: (px) => {
      termRef.current.options.fontSize = px;
    },
  });

describe("useSerialControls — settings as single source of truth", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.resolve(baseSettings);
      return Promise.resolve(undefined as never);
    });
  });

  it("seeds toolbar state from persisted settings on mount", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useControlsFor(termRef));

    await waitFor(() => {
      expect(result.current.fontSize).toBe(18);
    });
    expect(result.current.lineEnding).toBe("lf_to_crlf");
    expect(result.current.localEcho).toBe(true);
    expect(result.current.echoes("s1")).toBe(true);
  });

  it("applyAppSettings syncs toolbar state without re-persisting", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useControlsFor(termRef));
    await waitFor(() => expect(result.current.fontSize).toBe(18));
    mockInvoke.mockClear();

    act(() => {
      result.current.applyAppSettings({
        ...baseSettings,
        font_size: 24,
        line_ending: "raw",
        local_echo: false,
      });
    });

    expect(result.current.fontSize).toBe(24);
    expect(result.current.lineEnding).toBe("raw");
    expect(result.current.localEcho).toBe(false);
    expect(result.current.echoes("s1")).toBe(false);
    // applyAppSettings must not write back to disk.
    expect(mockInvoke).not.toHaveBeenCalledWith("update_settings", expect.anything());
  });

  it("font-size change applies to the terminal and persists a merged update_settings", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useControlsFor(termRef));
    await waitFor(() => expect(result.current.fontSize).toBe(18));
    mockInvoke.mockClear();

    act(() => result.current.handleFontSizeChange(1));

    expect(result.current.fontSize).toBe(19);
    expect(termRef.current.options.fontSize).toBe(19);
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", expect.objectContaining({
      newSettings: { ...baseSettings, font_size: 19 },
    }));
  });

  it("line-ending change updates state and persists", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useControlsFor(termRef));
    await waitFor(() => expect(result.current.lineEnding).toBe("lf_to_crlf"));
    mockInvoke.mockClear();

    await act(async () => result.current.handleLineEndingChange("cr_to_lf"));

    expect(result.current.lineEnding).toBe("cr_to_lf");
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", expect.objectContaining({
      newSettings: { ...baseSettings, line_ending: "cr_to_lf" },
    }));
  });

  it("echo toggle flips the state typing reads and persists", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useControlsFor(termRef));
    await waitFor(() => expect(result.current.localEcho).toBe(true));
    mockInvoke.mockClear();

    await act(async () => result.current.handleToggleEcho());

    expect(result.current.localEcho).toBe(false);
    expect(result.current.echoes("s1")).toBe(false);
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", expect.objectContaining({
      newSettings: { ...baseSettings, local_echo: false },
    }));
  });

  // gh #358: one session's echo used to be every session's.
  it("keeps echo per session, until Settings changes it for all", async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === "get_settings"
        ? Promise.resolve({ ...baseSettings, local_echo: false })
        : Promise.resolve(undefined as never)
    );
    const args = { writeln: vi.fn(), setFontSize: vi.fn() };
    const { result, rerender } = renderHook(
      ({ sessionId }) => useSerialControls({ ...args, sessionId }),
      { initialProps: { sessionId: "a" } }
    );
    await waitFor(() => expect(result.current.fontSize).toBe(18));
    rerender({ sessionId: "b" });
    await act(async () => result.current.handleToggleEcho());
    // The write comes back as a settings-changed event; that is not a new
    // choice for the other sessions.
    act(() => result.current.applyAppSettings({ ...baseSettings, local_echo: true }));
    expect([result.current.echoes("a"), result.current.echoes("b")]).toEqual([false, true]);
    rerender({ sessionId: "a" });
    expect(result.current.localEcho).toBe(false);

    act(() => result.current.applyAppSettings({ ...baseSettings, local_echo: false }));
    expect([result.current.echoes("a"), result.current.echoes("b")]).toEqual([false, false]);
  });

  it("font-size change clamps to the 6..72 range", async () => {
    const termRef = makeTermRef();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_settings")
        return Promise.resolve({ ...baseSettings, font_size: 72 });
      return Promise.resolve(undefined as never);
    });
    const { result } = renderHook(() => useControlsFor(termRef));
    await waitFor(() => expect(result.current.fontSize).toBe(72));

    act(() => result.current.handleFontSizeChange(1));
    expect(result.current.fontSize).toBe(72);
  });
});

// ── Session logging (gh #265) ────────────────────────────────────────────────
//
// The Log button opened its save dialog, took a path, and then did nothing: the
// call sent `{ path, format }` while `log_start` takes a required
// `timestamped: bool` (lib.rs). Tauri resolves arguments by parameter name, so
// every call was rejected before the body ran — and the catch logged to the
// console only, so the failure was invisible. These pin the payload on both
// sides; a rename in either place fails here.

describe("useSerialControls: log_start payload (gh #265)", () => {
  const terminalRef = { current: { writeln: vi.fn() } } as never;

  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockResolvedValue(undefined as never);
    mockSave.mockResolvedValue("/tmp/session.log");
  });

  it("sends `timestamped`, not `format`", async () => {
    const { result } = renderHook(() => useControlsFor(terminalRef));
    await act(async () => {
      await result.current.handleLogToggle();
    });

    const call = mockInvoke.mock.calls.find((c) => c[0] === "log_start");
    expect(call, "log_start was never invoked").toBeDefined();
    const args = call![1] as Record<string, unknown>;
    expect(args).toEqual({ path: "/tmp/session.log", timestamped: false, sessionId: "s1" });
    // The old shape, spelled out so a revert is unmistakable.
    expect(args).not.toHaveProperty("format");
    expect(typeof args.timestamped).toBe("boolean");
  });

  it("carries the Timestamped selection through to the backend", async () => {
    const { result } = renderHook(() => useControlsFor(terminalRef));
    act(() => result.current.setLogTimestamped(true));
    await act(async () => {
      await result.current.handleLogToggle();
    });

    const call = mockInvoke.mock.calls.find((c) => c[0] === "log_start");
    expect((call![1] as Record<string, unknown>).timestamped).toBe(true);
  });

  it("latches only when the backend accepted the call", async () => {
    const { result } = renderHook(() => useControlsFor(terminalRef));
    await act(async () => {
      await result.current.handleLogToggle();
    });
    expect(result.current.logging).toBe(true);
  });

  it("tells the user when log_start fails, rather than only the console", async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === "log_start"
        ? Promise.reject(new Error("missing required key timestamped"))
        : (Promise.resolve(undefined) as never)
    );
    const { result } = renderHook(() => useControlsFor(terminalRef));
    await act(async () => {
      await result.current.handleLogToggle();
    });

    expect(result.current.logging).toBe(false);
    const written = (terminalRef as unknown as { current: { writeln: ReturnType<typeof vi.fn> } })
      .current.writeln.mock.calls.flat().join("\n");
    expect(written).toMatch(/missing required key timestamped/);
  });

  it("does not invoke anything when the save dialog is cancelled", async () => {
    mockSave.mockResolvedValue(null);
    const { result } = renderHook(() => useControlsFor(terminalRef));
    await act(async () => {
      await result.current.handleLogToggle();
    });
    expect(mockInvoke.mock.calls.some((c) => c[0] === "log_start")).toBe(false);
    expect(result.current.logging).toBe(false);
  });
});

// ── Font size reaches the other viewers (gh #237) ────────────────────────────

describe("useSerialControls: the font stepper publishes the size (gh #237)", () => {
  const terminalRef = {
    current: { options: { fontSize: 14 }, writeln: vi.fn() },
  } as never;

  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockResolvedValue(undefined as never);
    document.documentElement.style.removeProperty("--terminal-font-size");
  });

  it("writes the CSS variable the hex and decoder panes read", () => {
    const { result } = renderHook(() => useControlsFor(terminalRef));
    act(() => result.current.handleFontSizeChange(2));

    // The stepper is the fast path: waiting for the settings round trip would
    // leave the panes a frame behind the terminal on every click.
    expect(
      document.documentElement.style.getPropertyValue("--terminal-font-size"),
    ).toBe("16px");
  });

  it("still applies to the terminal itself, and clamps at the range ends", () => {
    const { result } = renderHook(() => useControlsFor(terminalRef));
    act(() => result.current.handleFontSizeChange(1));
    expect(
      (terminalRef as unknown as { current: { options: { fontSize: number } } })
        .current.options.fontSize,
    ).toBe(15);

    // The stepper shares the Settings slider's 6..72 range, and the published
    // variable must not run past it either.
    act(() => result.current.handleFontSizeChange(1000));
    expect(document.documentElement.style.getPropertyValue("--terminal-font-size")).toBe("72px");
    act(() => result.current.handleFontSizeChange(-1000));
    expect(document.documentElement.style.getPropertyValue("--terminal-font-size")).toBe("6px");
  });
});
