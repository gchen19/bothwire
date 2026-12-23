import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import usePanelVisibility from "../hooks/usePanelVisibility";
import { __resetSettingsSync } from "../settingsSync";
import type { AppSettings } from "../components/SettingsPanel";

const mockInvoke = vi.mocked(invoke);

const baseSettings: AppSettings = {
  font_size: 14,
  font_family: "JetBrains Mono",
  line_ending: "cr_to_crlf",
  local_echo: false,
  echo_tx_gray: false,
  scrollback: 10000,
  theme: "dark",
  language: "en",
  sidebar_mode: "expanded",
  sidebar_width: 220,
  layout: "sidebar",
  show_hex_view: false,
  show_decoder: false,
  show_activity: false,
  show_script: false,
  terminal_pane_width: 0,
  script_panel_height: 0,
  default_baud: 115200,
  default_data_bits: 8,
  default_stop_bits: 1,
  default_parity: "none",
  default_flow_control: "none",
  hex_color_rules: [],
  keybindings: {},
};

/** Install a `get_settings` response for the next mount. */
function mockSettings(overrides: Partial<AppSettings> = {}) {
  const settings = { ...baseSettings, ...overrides };
  mockInvoke.mockImplementation((cmd: string) => {
    if (cmd === "get_settings") return Promise.resolve(settings as never);
    return Promise.resolve(undefined as never);
  });
  return settings;
}

/** The `newSettings` payload of the last `update_settings` call. */
function lastWrite(): AppSettings | undefined {
  const calls = mockInvoke.mock.calls.filter((c) => c[0] === "update_settings");
  return calls.length
    ? ((calls[calls.length - 1][1] as { newSettings: AppSettings }).newSettings)
    : undefined;
}

function writeCount(): number {
  return mockInvoke.mock.calls.filter((c) => c[0] === "update_settings").length;
}

describe("usePanelVisibility — persisted panel layout (gh #193)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    __resetSettingsSync();
  });

  it("seeds panel visibility from persisted settings on mount", async () => {
    mockSettings({
      sidebar_mode: "rail",
      show_hex_view: true,
      show_decoder: true,
      show_script: true,
    });

    const { result } = renderHook(() => usePanelVisibility());

    await waitFor(() => expect(result.current.showHexView).toBe(true));
    expect(result.current.sidebarMode).toBe("rail");
    expect(result.current.showDecoder).toBe(true);
    expect(result.current.showScript).toBe(true);
  });

  it("does not write settings back on mount", async () => {
    mockSettings({ show_hex_view: true });

    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(result.current.showHexView).toBe(true));
    // Give the debounce window a chance to fire.
    await new Promise((r) => setTimeout(r, 300));

    expect(writeCount()).toBe(0);
  });

  it("saves whole pixels, since the backend rejects a fraction (gh #356)", async () => {
    mockSettings();
    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_settings"));

    // What a drag gives on a display scaled to 125%.
    act(() => {
      result.current.setTerminalPaneWidth(512.4);
      result.current.setScriptPanelHeight(259.6);
    });

    await waitFor(() => expect(lastWrite()?.terminal_pane_width).toBe(512));
    expect(lastWrite()?.script_panel_height).toBe(260);
  });

  it("persists a hex toggle (as a toolbar button or keybinding would fire it)", async () => {
    mockSettings();
    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_settings"));

    act(() => result.current.toggleHexView());

    await waitFor(() => expect(lastWrite()?.show_hex_view).toBe(true));
    // Unrelated fields survive the whole-struct write.
    expect(lastWrite()?.font_family).toBe("JetBrains Mono");
    expect(lastWrite()?.theme).toBe("dark");
  });

  it("persists decoder, script and sessions-pane visibility", async () => {
    mockSettings();
    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_settings"));

    act(() => result.current.toggleDecoder());
    await waitFor(() => expect(lastWrite()?.show_decoder).toBe(true));

    act(() => result.current.toggleScript());
    await waitFor(() => expect(lastWrite()?.show_script).toBe(true));

    // The pane is a tri-state now (gh #192), persisted through the same path.
    act(() => result.current.cycleSidebarMode());
    await waitFor(() => expect(lastWrite()?.sidebar_mode).toBe("rail"));

    // Each field kept its value across the later writes.
    expect(lastWrite()?.show_decoder).toBe(true);
    expect(lastWrite()?.show_script).toBe(true);
  });

  it("coalesces rapid toggling into a single write", async () => {
    mockSettings();
    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_settings"));

    act(() => {
      result.current.toggleHexView();
      result.current.toggleDecoder();
      result.current.toggleScript();
    });

    await waitFor(() => expect(writeCount()).toBe(1));
    await new Promise((r) => setTimeout(r, 300));
    expect(writeCount()).toBe(1);
    expect(lastWrite()).toMatchObject({
      show_hex_view: true,
      show_decoder: true,
      show_script: true,
    });
  });

  // gh #230 — the Activity panel joins the same persistence path. Asserted
  // rather than assumed: the hook's contract is that a new panel needs three
  // edits (seed, equality check, write-back patch), and missing any one is
  // silent — a missed equality check makes the hook write on every mount, which
  // is exactly how the two tests above started failing when the field landed.
  it("seeds, persists and re-applies the Activity panel like the others", async () => {
    mockSettings({ show_activity: true });
    const { result } = renderHook(() => usePanelVisibility());

    // Seeded from disk.
    await waitFor(() => expect(result.current.showActivity).toBe(true));
    // …and seeding alone must not write anything back.
    await new Promise((r) => setTimeout(r, 300));
    expect(writeCount()).toBe(0);

    // Toggling persists.
    act(() => result.current.toggleActivity());
    await waitFor(() => expect(lastWrite()?.show_activity).toBe(false));

    // Reset to Defaults reaches it.
    act(() => result.current.applyPanelSettings({ ...baseSettings, show_activity: true }));
    await waitFor(() => expect(result.current.showActivity).toBe(true));
  });

  it("applyPanelSettings (Settings save / Reset to Defaults) re-applies without re-persisting", async () => {
    mockSettings({ show_hex_view: true, show_decoder: true, show_script: true });
    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(result.current.showHexView).toBe(true));

    // Reset to Defaults hands back the default struct.
    act(() => result.current.applyPanelSettings({ ...baseSettings }));

    await waitFor(() => expect(result.current.showHexView).toBe(false));
    expect(result.current.showDecoder).toBe(false);
    expect(result.current.showScript).toBe(false);
    expect(result.current.sidebarMode).toBe("expanded");

    await new Promise((r) => setTimeout(r, 300));
    expect(writeCount()).toBe(0); // the caller already wrote it
  });

  it("does not write anything when settings failed to load", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_settings") return Promise.reject(new Error("nope"));
      return Promise.resolve(undefined as never);
    });

    const { result } = renderHook(() => usePanelVisibility());
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("get_settings"));

    act(() => result.current.toggleHexView());
    await new Promise((r) => setTimeout(r, 300));

    // No cached base struct, so a partial write is never guessed at.
    expect(writeCount()).toBe(0);
    expect(result.current.showHexView).toBe(true);
  });
});
