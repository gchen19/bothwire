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
    const settingsArg = (updateCall as any[])[1].newSettings;
    expect(settingsArg.keybindings.toggle_hex).toBe("Cmd+Alt+J");
  });

  // gh #356: every save was rejected for months and nobody was told.
  it("says so when a save fails, and still applies the change", async () => {
    const working = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === "update_settings" ? Promise.reject("disk full") : working(cmd, args)
    );
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    fireEvent.change(await screen.findByTestId("settings-layout"), { target: { value: "tabs" } });

    expect(await screen.findByRole("alert")).toHaveTextContent(/disk full/);
    expect(onSettingsChanged).toHaveBeenCalledWith(expect.objectContaining({ layout: "tabs" }));

    // The next save that works takes the message away.
    vi.mocked(invoke).mockImplementation(working);
    fireEvent.change(screen.getByTestId("settings-layout"), { target: { value: "sidebar" } });
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  it("says so when Reset to Defaults fails", async () => {
    const working = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === "reset_settings" ? Promise.reject("disk full") : working(cmd, args)
    );
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    fireEvent.click(await screen.findByTestId("settings-reset"));
    expect(await screen.findByRole("alert")).toHaveTextContent(/reset.*disk full/);
    vi.mocked(invoke).mockImplementation(working);
  });

  it("says so when Reset fails after a failed save, and drops both once it works", async () => {
    const working = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation((cmd, args) =>
      cmd === "update_settings" || cmd === "reset_settings"
        ? Promise.reject("disk full")
        : working(cmd, args)
    );
    render(
      <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
    );
    fireEvent.change(await screen.findByTestId("settings-layout"), { target: { value: "tabs" } });
    await screen.findByTestId("settings-save-error");
    fireEvent.click(screen.getByTestId("settings-reset"));
    expect(await screen.findByTestId("settings-reset-error")).toHaveTextContent(/disk full/);
    // The unsaved change is still there, and still unsaved.
    expect(screen.getByTestId("settings-save-error")).toBeInTheDocument();

    vi.mocked(invoke).mockImplementation(working);
    fireEvent.click(screen.getByTestId("settings-reset"));
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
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
        newSettings: expect.objectContaining({ echo_tx_gray: true }),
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
      expect.objectContaining({ newSettings: expect.objectContaining({ layout: "tabs" }) })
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
        newSettings: expect.objectContaining({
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
      expect.objectContaining({ newSettings: expect.objectContaining({ language: "es" }) })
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
          newSettings: expect.objectContaining({ mode: "system", theme: "system" }),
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
          newSettings: expect.objectContaining({ theme_light: "light" }),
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

  // ── Form consistency (gh #241) and control names (gh #272) ────────────────

  describe("form consistency (gh #241, gh #272)", () => {
    /** The section heading a control sits under. */
    const sectionOf = (el: HTMLElement) =>
      el.closest(".settings-section")?.querySelector(".settings-section-title")
        ?.textContent ?? "";

    it("names every select and input, so a screen reader can say what it changes", async () => {
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      await screen.findByTestId("settings-language");

      // Asserted through the association rather than through the English text:
      // an earlier test in this file switches the UI language, and a name that
      // is only correct in one locale is not the invariant gh #272 is about.
      for (const id of [
        "settings-language",
        "settings-font-family",
        "settings-font-size",
        "settings-theme-mode",
        "settings-theme-dark",
        "settings-theme-light",
        "settings-layout",
        "settings-line-ending",
        "settings-scrollback",
        "settings-auto-reconnect",
        "settings-local-echo",
        "settings-echo-tx-gray",
        "settings-baud",
        "settings-data-bits",
        "settings-stop-bits",
        "settings-parity",
        "settings-flow-control",
      ]) {
        const control = screen.getByTestId(id);
        expect(control.id, `${id} has no id to be labelled by`).toBe(id);
        const label = document.querySelector<HTMLLabelElement>(`label[for="${id}"]`);
        expect(label, `${id} has no <label for>`).not.toBeNull();
        expect(label!.textContent?.trim().length, `${id}'s label is empty`).toBeGreaterThan(0);
        // Clicking the visible label focuses the control — free with a real
        // association, and impossible with a sibling <span>.
        expect(label!.control ?? label!.htmlFor).toBeTruthy();
      }
    });

    it("keeps the theme triplet contiguous, with auto-reconnect out of it", async () => {
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      await screen.findByTestId("settings-theme-mode");

      // Auto-reconnect is a connection default (gh #183) and used to sit
      // between Theme mode and the two theme pickers, splitting the one group
      // in this dialog that most needs to read as a group.
      const autoReconnect = screen.getByTestId("settings-auto-reconnect");
      expect(sectionOf(autoReconnect)).not.toMatch(/Appearance/i);

      const appearance = screen
        .getByTestId("settings-theme-mode")
        .closest(".settings-section")!;
      const rows = [...appearance.querySelectorAll(".settings-row")];
      const at = (id: string) =>
        rows.findIndex((r) => r.querySelector(`[data-testid="${id}"]`));
      expect(at("settings-theme-dark")).toBe(at("settings-theme-mode") + 1);
      expect(at("settings-theme-light")).toBe(at("settings-theme-mode") + 2);
    });

    it("gives every checkbox one treatment", async () => {
      render(
        <SettingsPanel open={true} onClose={onClose} onSettingsChanged={onSettingsChanged} />
      );
      await screen.findByTestId("settings-local-echo");
      // Local Echo and Echo TX as gray were unstyled native boxes hugging their
      // text while Auto-reconnect used the right-aligned control — two styles
      // in one dialog.
      for (const id of [
        "settings-local-echo",
        "settings-echo-tx-gray",
        "settings-auto-reconnect",
      ]) {
        const box = screen.getByTestId(id);
        expect(box.className).toContain("settings-checkbox");
        // Label beside the control, not wrapped around it.
        expect(box.closest("label")).toBeNull();
      }
    });
  });
});
