import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import SettingsPanel from "../components/SettingsPanel";
import { __setPlatformForTests } from "../platform";

// Shortcut labels are platform-dependent since gh #233, so the suite must not
// depend on whichever machine is running it.
afterEach(() => __setPlatformForTests(null));

// Mock Tauri invoke — route each command to a canned response so the panel
// can render. Add a new branch when you wire a new IPC command into the panel.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockImplementation((cmd: string) => {
    switch (cmd) {
      case "get_settings":
      case "reset_settings":
      case "update_settings":
        return Promise.resolve({
          font_size: 14,
          font_family: "JetBrains Mono",
          line_ending: "cr_to_crlf",
          local_echo: false,
          echo_tx_gray: false,
          scrollback: 10000,
          theme: "dark",
          language: "en",
          sidebar_mode: "rail",
          sidebar_width: 260,
          layout: "sidebar",
          show_hex_view: false,
          show_decoder: false,
          show_script: false,
          default_baud: 115200,
          default_data_bits: 8,
          default_stop_bits: 1,
          default_parity: "none",
          default_flow_control: "none",
          keybindings: {
            toggle_hex: "Cmd+Shift+H",
            send_break: "Cmd+B",
            run_macro_1: "Ctrl+1",
          },
        });
      case "json_plugins_list":
      case "protocol_dictionaries_list":
        return Promise.resolve([]);
      default:
        return Promise.resolve(null);
    }
  }),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

describe("SettingsPanel", () => {
  const onClose = vi.fn();
  const onSettingsChanged = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("does not render when closed", () => {
    render(
      <SettingsPanel open={false} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    expect(screen.queryByText("Settings")).not.toBeInTheDocument();
  });

  it("renders with expected sections when open", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    // Wait for the invoke to resolve and state to update
    expect(await screen.findByText("Appearance")).toBeInTheDocument();
    expect(screen.getByText("Terminal")).toBeInTheDocument();
    expect(screen.getByText("Default Serial Config")).toBeInTheDocument();
    expect(screen.getByText("Decoder Plugins")).toBeInTheDocument();
    expect(screen.getByText("Protocol Dictionaries")).toBeInTheDocument();
    expect(screen.getByText("Keyboard Shortcuts")).toBeInTheDocument();
  });

  it("renders keyboard shortcut rows with current bindings", async () => {
    __setPlatformForTests("macos");
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const toggleHex = await screen.findByTestId("keybinding-button-toggle_hex");
    expect(toggleHex).toHaveTextContent("Cmd+Shift+H");
    // An action that ships unbound should render "Unbound".
    expect(screen.getByTestId("keybinding-button-send_file")).toHaveTextContent(
      "Unbound"
    );
  });

  // The panel is where a Linux user finds out what to press, so it has to show
  // the binding that will actually fire — not the macOS one the settings file
  // still holds (gh #233).
  it("renders the platform's shortcut, not the stored macOS one, off macOS", async () => {
    __setPlatformForTests("linux");
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const toggleHex = await screen.findByTestId("keybinding-button-toggle_hex");
    expect(toggleHex).toHaveTextContent("Ctrl+Shift+H");
    expect(toggleHex).not.toHaveTextContent("Cmd");
    expect(screen.getByTestId("keybinding-button-send_file")).toHaveTextContent(
      "Unbound"
    );
  });

  it("records a new shortcut on key press", async () => {
    const { fireEvent } = await import("@testing-library/react");
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const btn = await screen.findByTestId("keybinding-button-toggle_hex");
    fireEvent.click(btn);
    expect(btn).toHaveTextContent("Press keys…");
    fireEvent.keyDown(btn, { key: "j", metaKey: true, altKey: true });

    const { invoke } = await import("@tauri-apps/api/core");
    const calls = (invoke as unknown as { mock: { calls: unknown[][] } }).mock.calls;
    const updateCall = calls.find((c) => c[0] === "update_settings");
    expect(updateCall).toBeTruthy();
    const settingsArg = (updateCall as any[])[1].settings;
    expect(settingsArg.keybindings.toggle_hex).toBe("Cmd+Alt+J");
  });

  it("shows empty state when no decoder plugins are loaded", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    expect(await screen.findByText("No plugins loaded.")).toBeInTheDocument();
    expect(screen.getByTestId("plugin-import")).toBeInTheDocument();
  });

  it("shows empty state when no protocol dictionaries are loaded", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    expect(await screen.findByText("No protocol dictionaries loaded.")).toBeInTheDocument();
    expect(screen.getByTestId("dictionary-import")).toBeInTheDocument();
  });

  it("renders font family dropdown", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = await screen.findByTestId("settings-font-family");
    expect(select).toBeInTheDocument();
  });

  it("renders font size slider", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const slider = await screen.findByTestId("settings-font-size");
    expect(slider).toBeInTheDocument();
  });

  it("renders reset to defaults button", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    expect(await screen.findByTestId("settings-reset")).toBeInTheDocument();
  });

  it("renders baud rate dropdown", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = await screen.findByTestId("settings-baud");
    expect(select).toBeInTheDocument();
  });

  it("renders scrollback input", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const input = await screen.findByTestId("settings-scrollback");
    expect(input).toBeInTheDocument();
  });

  it("renders the echo-TX-as-gray toggle", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const toggle = await screen.findByTestId("settings-echo-tx-gray");
    expect(toggle).toBeInTheDocument();
    expect((toggle as HTMLInputElement).checked).toBe(false);
  });

  it("persists and notifies when echo-TX-as-gray is toggled on", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const toggle = await screen.findByTestId("settings-echo-tx-gray");
    fireEvent.click(toggle);

    expect(invoke).toHaveBeenCalledWith(
      "update_settings",
      expect.objectContaining({
        settings: expect.objectContaining({ echo_tx_gray: true }),
      })
    );
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ echo_tx_gray: true })
      )
    );
  });

  it("notifies the parent with the new font size, family, and scrollback (issue #114)", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );

    const slider = (await screen.findByTestId("settings-font-size")) as HTMLInputElement;
    fireEvent.change(slider, { target: { value: "22" } });
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ font_size: 22 })
      )
    );

    const family = (await screen.findByTestId("settings-font-family")) as HTMLSelectElement;
    fireEvent.change(family, { target: { value: "Fira Code" } });
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ font_family: "Fira Code" })
      )
    );

    const scrollback = (await screen.findByTestId("settings-scrollback")) as HTMLInputElement;
    fireEvent.change(scrollback, { target: { value: "25000" } });
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ scrollback: 25000 })
      )
    );
  });

  it("notifies the parent when local echo and line ending change (issue #114)", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );

    const echo = await screen.findByTestId("settings-local-echo");
    fireEvent.click(echo);
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ local_echo: true })
      )
    );

    const lineEnding = (await screen.findByTestId("settings-line-ending")) as HTMLSelectElement;
    fireEvent.change(lineEnding, { target: { value: "lf_to_crlf" } });
    await waitFor(() =>
      expect(onSettingsChanged).toHaveBeenCalledWith(
        expect.objectContaining({ line_ending: "lf_to_crlf" })
      )
    );
  });

  it("renders the session layout dropdown defaulting to sidebar", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = (await screen.findByTestId("settings-layout")) as HTMLSelectElement;
    expect(select).toBeInTheDocument();
    expect(select.value).toBe("sidebar");
  });

  it("persists a layout change and notifies the parent", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const { invoke } = await import("@tauri-apps/api/core");
    const user = userEvent.setup();
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = (await screen.findByTestId("settings-layout")) as HTMLSelectElement;
    await user.selectOptions(select, "tabs");
    expect(invoke).toHaveBeenCalledWith(
      "update_settings",
      expect.objectContaining({ settings: expect.objectContaining({ layout: "tabs" }) })
    );
    expect(onSettingsChanged).toHaveBeenCalledWith(
      expect.objectContaining({ layout: "tabs" })
    );
  });

  // gh #192 — the sessions-pane mode/width live in AppSettings but are driven
  // from the toolbar/keyboard, not this panel. They must survive a panel save
  // untouched, otherwise editing any setting would silently reset the pane.
  it("round-trips sidebar_mode and sidebar_width through a settings save", async () => {
    const { userEvent } = await import("@testing-library/user-event");
    const { invoke } = await import("@tauri-apps/api/core");
    const user = userEvent.setup();
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = (await screen.findByTestId("settings-layout")) as HTMLSelectElement;
    await user.selectOptions(select, "tabs");
    expect(invoke).toHaveBeenCalledWith(
      "update_settings",
      expect.objectContaining({
        settings: expect.objectContaining({
          sidebar_mode: "rail",
          sidebar_width: 260,
        }),
      })
    );
    expect(onSettingsChanged).toHaveBeenCalledWith(
      expect.objectContaining({ sidebar_mode: "rail", sidebar_width: 260 })
    );
  });

  it("renders the language selector with supported locales", async () => {
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = await screen.findByTestId("settings-language");
    expect(select).toBeInTheDocument();
    // English + Spanish seed locales must both be offered.
    expect(screen.getByRole("option", { name: "English" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Español" })).toBeInTheDocument();
  });

  it("persists the chosen language via update_settings", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    const select = await screen.findByTestId("settings-language");
    fireEvent.change(select, { target: { value: "es" } });
    expect(invoke).toHaveBeenCalledWith(
      "update_settings",
      expect.objectContaining({ settings: expect.objectContaining({ language: "es" }) })
    );
  });

  // gh #181 — mode and named themes are separate controls now.
  describe("theme controls", () => {
    it("offers mode plus a theme picker per appearance", async () => {
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      expect(await screen.findByTestId("settings-theme-mode")).toBeInTheDocument();
      expect(screen.getByTestId("settings-theme-dark")).toBeInTheDocument();
      expect(screen.getByTestId("settings-theme-light")).toBeInTheDocument();
    });

    it("persists mode, mirroring it into the legacy field", async () => {
      const { invoke } = await import("@tauri-apps/api/core");
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      fireEvent.change(await screen.findByTestId("settings-theme-mode"), {
        target: { value: "system" },
      });
      expect(invoke).toHaveBeenCalledWith(
        "update_settings",
        expect.objectContaining({
          settings: expect.objectContaining({ mode: "system", theme: "system" }),
        })
      );
    });

    it("persists the named theme for an appearance", async () => {
      const { invoke } = await import("@tauri-apps/api/core");
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      fireEvent.change(await screen.findByTestId("settings-theme-light"), {
        target: { value: "light" },
      });
      expect(invoke).toHaveBeenCalledWith(
        "update_settings",
        expect.objectContaining({
          settings: expect.objectContaining({ theme_light: "light" }),
        })
      );
    });

    it("shows the mode from a pre-#181 settings file", async () => {
      // Legacy files carry only `theme`; the control must still reflect it.
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      const mode = (await screen.findByTestId("settings-theme-mode")) as HTMLSelectElement;
      expect(mode.value).toBe("dark");
    });
  });
});
