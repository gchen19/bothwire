import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import useSerialControls from "../hooks/useSerialControls";
import type { AppSettings } from "../components/SettingsPanel";

// The global setup mock resolves invoke() to []. Override per-test so
// get_settings returns a real settings object.
const mockInvoke = vi.mocked(invoke);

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
    const { result } = renderHook(() => useSerialControls(termRef));

    await waitFor(() => {
      expect(result.current.fontSize).toBe(18);
    });
    expect(result.current.lineEnding).toBe("lf_to_crlf");
    expect(result.current.localEcho).toBe(true);
    expect(result.current.localEchoRef.current).toBe(true);
  });

  it("applyAppSettings syncs toolbar state without re-persisting", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useSerialControls(termRef));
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
    expect(result.current.localEchoRef.current).toBe(false);
    // applyAppSettings must not write back to disk.
    expect(mockInvoke).not.toHaveBeenCalledWith("update_settings", expect.anything());
  });

  it("font-size change applies to the terminal and persists a merged update_settings", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useSerialControls(termRef));
    await waitFor(() => expect(result.current.fontSize).toBe(18));
    mockInvoke.mockClear();

    act(() => result.current.handleFontSizeChange(1));

    expect(result.current.fontSize).toBe(19);
    expect(termRef.current.options.fontSize).toBe(19);
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", {
      settings: { ...baseSettings, font_size: 19 },
    });
  });

  it("line-ending change updates state and persists", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useSerialControls(termRef));
    await waitFor(() => expect(result.current.lineEnding).toBe("lf_to_crlf"));
    mockInvoke.mockClear();

    await act(async () => result.current.handleLineEndingChange("cr_to_lf"));

    expect(result.current.lineEnding).toBe("cr_to_lf");
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", {
      settings: { ...baseSettings, line_ending: "cr_to_lf" },
    });
  });

  it("echo toggle flips state/ref and persists", async () => {
    const termRef = makeTermRef();
    const { result } = renderHook(() => useSerialControls(termRef));
    await waitFor(() => expect(result.current.localEcho).toBe(true));
    mockInvoke.mockClear();

    await act(async () => result.current.handleToggleEcho());

    expect(result.current.localEcho).toBe(false);
    expect(result.current.localEchoRef.current).toBe(false);
    expect(mockInvoke).toHaveBeenCalledWith("update_settings", {
      settings: { ...baseSettings, local_echo: false },
    });
  });

  it("font-size change clamps to the 6..72 range", async () => {
    const termRef = makeTermRef();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_settings")
        return Promise.resolve({ ...baseSettings, font_size: 72 });
      return Promise.resolve(undefined as never);
    });
    const { result } = renderHook(() => useSerialControls(termRef));
    await waitFor(() => expect(result.current.fontSize).toBe(72));

    act(() => result.current.handleFontSizeChange(1));
    expect(result.current.fontSize).toBe(72);
  });
});
