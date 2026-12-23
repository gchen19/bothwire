// Keyboard behaviour of every modal dialog (gh #322).
//
// axe (e2e/specs/a11y.e2e.ts) can say a dialog has a name. It cannot say
// whether a keyboard user who opens one ends up inside it, can stay inside it,
// can leave it, and lands back where they were. Before gh #322 none of the five
// dialogs did any of the four: focus stayed on the button behind the overlay,
// Tab walked out into the page the overlay covers, Escape did nothing, and
// closing dropped focus on <body>.
//
// Each dialog is driven the way a keyboard user drives it: an opener button is
// focused with Tab and activated with Enter, never clicked.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { useState, type ReactNode } from "react";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import ConnectionDialog from "../components/ConnectionDialog";
import SettingsPanel from "../components/SettingsPanel";
import TransferDialog from "../components/TransferDialog";
import ProfileManager from "../components/ProfileManager";
import MacroEditor from "../components/MacroEditor";
import { tabbables } from "../hooks/useModalDialog";

const SETTINGS = {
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
  show_script: false,
  default_baud: 115200,
  default_data_bits: 8,
  default_stop_bits: 1,
  default_parity: "none",
  default_flow_control: "none",
  hex_color_rules: [{ pattern: "0D", color: "#ff0000" }],
  keybindings: {},
};

const PROFILES = [
  {
    id: "p1",
    name: "Arduino Uno",
    port: "/dev/ttyUSB0",
    baud_rate: 9600,
    data_bits: 8,
    stop_bits: 1,
    parity: "none",
    flow_control: "none",
    last_used: null,
  },
];

const MACROS = [
  {
    id: "m1",
    name: "Reset",
    actions: [{ action_type: "send_text", text: "AT+RST", delay_ms: null }],
    shortcut_number: 1,
  },
];

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(invoke).mockImplementation(((cmd: string) => {
    switch (cmd) {
      case "get_settings":
      case "update_settings":
      case "reset_settings":
        return Promise.resolve({ ...SETTINGS });
      case "list_ports":
        return Promise.resolve([{ path: "/dev/ttyUSB0" }]);
      case "profile_list":
        return Promise.resolve(PROFILES);
      case "macro_list":
        return Promise.resolve(MACROS);
      default:
        return Promise.resolve([]);
    }
  }) as never);
});

/**
 * An opener, the dialog, and a control after it — so "focus escaped the
 * dialog" has somewhere real to escape *to*, as the page behind the overlay is
 * in the app.
 */
function Harness({
  dialog,
}: {
  dialog: (open: boolean, onClose: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button onClick={() => setOpen(true)}>Open dialog</button>
      <button>Behind the overlay</button>
      {dialog(open, () => setOpen(false))}
    </>
  );
}

interface Case {
  name: string;
  /** Accessible name the dialog must carry. */
  title: RegExp;
  dialog: (open: boolean, onClose: () => void) => ReactNode;
}

const CASES: Case[] = [
  {
    name: "connection dialog",
    title: /new connection/i,
    dialog: (open, onClose) => (
      <ConnectionDialog open={open} onClose={onClose} onConnect={vi.fn()} />
    ),
  },
  {
    name: "Settings",
    title: /settings/i,
    dialog: (open, onClose) => (
      <SettingsPanel open={open} onClose={onClose} onSettingsChanged={vi.fn()} />
    ),
  },
  {
    name: "transfer dialog",
    title: /transfer/i,
    dialog: (open, onClose) => <TransferDialog open={open} onClose={onClose} />,
  },
  {
    name: "profile manager",
    title: /profiles/i,
    dialog: (open, onClose) => (
      <ProfileManager open={open} onClose={onClose} onConnect={vi.fn()} />
    ),
  },
  {
    name: "macro editor",
    title: /macros/i,
    dialog: (open, onClose) => (
      <MacroEditor open={open} onClose={onClose} onMacrosChanged={vi.fn()} />
    ),
  },
];

/**
 * A walk presses Tab once per stop, and Settings has dozens of stops, so these
 * tests are long by design: on the slower Windows runner the Settings walk took
 * over 5 s, the default timeout. A timed-out attempt's loop also keeps pressing
 * Tab into its retry, which then fails on focus for an unrelated reason.
 */
const WALK_TIMEOUT_MS = 30_000;

/** Tab to the opener and press Enter; resolve with the opened dialog. */
async function openWithKeyboard(user: ReturnType<typeof userEvent.setup>) {
  await user.tab();
  const opener = screen.getByRole("button", { name: "Open dialog" });
  expect(opener).toHaveFocus();
  await user.keyboard("{Enter}");
  const dialog = await screen.findByRole("dialog");
  return { opener, dialog };
}

describe.each(CASES)("$name: keyboard (gh #322)", ({ title, dialog: renderDialog }) => {
  it("is a named modal dialog", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { dialog } = await openWithKeyboard(user);
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(screen.getByRole("dialog", { name: title })).toBe(dialog);
  });

  it("moves focus into the dialog when it opens", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { dialog } = await openWithKeyboard(user);
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    // Onto a control, not merely the dialog box: the first Tab stop.
    expect(document.activeElement).toBe(tabbables(dialog)[0]);
  });

  it("traps Tab: walking forward past the last control wraps to the first", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { dialog } = await openWithKeyboard(user);
    const stops = tabbables(dialog);
    expect(stops.length).toBeGreaterThan(1);

    // Focus starts on the first stop, so once round plus one more Tab crosses
    // the last-to-first wrap for real, and then steps off it.
    for (let i = 0; i < stops.length + 1; i++) {
      await user.tab();
      expect(
        dialog.contains(document.activeElement),
        `Tab #${i + 1} left the dialog for ${document.activeElement?.outerHTML.slice(0, 80)}`,
      ).toBe(true);
    }

    stops[stops.length - 1].focus();
    await user.tab();
    expect(document.activeElement).toBe(stops[0]);
  }, WALK_TIMEOUT_MS);

  it("traps Shift+Tab: walking back past the first control wraps to the last", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { dialog } = await openWithKeyboard(user);
    const stops = tabbables(dialog);

    for (let i = 0; i < stops.length + 1; i++) {
      await user.tab({ shift: true });
      expect(
        dialog.contains(document.activeElement),
        `Shift+Tab #${i + 1} left the dialog`,
      ).toBe(true);
    }

    stops[0].focus();
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(stops[stops.length - 1]);
  }, WALK_TIMEOUT_MS);

  it("closes on Escape and returns focus to the control that opened it", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { opener } = await openWithKeyboard(user);
    // From a control deep inside, not just the first one.
    await user.tab();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });

  it("returns focus to the opener when closed by its own Cancel/Close button", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={renderDialog} />);
    const { opener, dialog } = await openWithKeyboard(user);
    const close =
      within(dialog).queryByRole("button", { name: /^cancel$/i }) ??
      within(dialog).getByRole("button", { name: /^close$/i });
    close.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });
});

describe("Settings: Escape belongs to the shortcut recorder while it records", () => {
  it("cancels the recording without closing the dialog", async () => {
    const user = userEvent.setup();
    render(<Harness dialog={CASES[1].dialog} />);
    const { dialog } = await openWithKeyboard(user);
    const recorders = within(dialog).getAllByTestId(/^keybinding-button-/);
    recorders[0].focus();
    await user.keyboard("{Enter}");
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    // A second Escape, with nothing recording, is the dialog's.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("connection dialog: the connection types are a keyboard tablist", () => {
  it("is one Tab stop, walked with the arrow keys", async () => {
    const user = userEvent.setup();
    render(<ConnectionDialog open onClose={vi.fn()} onConnect={vi.fn()} />);
    const tablist = screen.getByRole("tablist");
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("tabindex"))).toEqual(["0", "-1", "-1", "-1", "-1"]);
    expect(within(tablist).getByRole("tab", { selected: true })).toBe(screen.getByTestId("tab-serial"));

    tabs[0].focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByTestId("tab-ssh")).toHaveFocus();
    expect(screen.getByTestId("tab-ssh")).toHaveAttribute("aria-selected", "true");
    // Selecting a tab shows its form.
    expect(screen.getByTestId("ssh-host")).toBeInTheDocument();

    await user.keyboard("{End}");
    expect(screen.getByTestId("tab-modbus")).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByTestId("tab-serial")).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByTestId("tab-modbus")).toHaveFocus();
    await user.keyboard("{Home}");
    expect(screen.getByTestId("tab-serial")).toHaveFocus();
  });

  // The defect this test found: the SSH host field's `autoFocus` fired every
  // time the arrow keys passed over SSH, pulling focus out of the tablist.
  it("only moves focus into the SSH form when SSH is chosen, not passed over", async () => {
    const user = userEvent.setup();
    render(<ConnectionDialog open onClose={vi.fn()} onConnect={vi.fn()} />);
    screen.getByTestId("tab-shell").focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByTestId("tab-ssh")).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    screen.getByTestId("tab-ssh").focus();
    await user.keyboard("{Enter}");
    expect(screen.getByTestId("ssh-host")).toHaveFocus();
  });
});

describe("transfer dialog: direction is a pair of toggles", () => {
  it("exposes which direction is on with aria-pressed, operable by keyboard", async () => {
    const user = userEvent.setup();
    render(<TransferDialog open onClose={vi.fn()} />);
    const send = screen.getByRole("button", { name: /send/i, pressed: true });
    const receive = screen.getByRole("button", { name: /receive/i, pressed: false });
    receive.focus();
    await user.keyboard(" ");
    expect(receive).toHaveAttribute("aria-pressed", "true");
    expect(send).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("group", { name: /direction/i })).toContainElement(receive);
  });

  it("names its protocol select", () => {
    render(<TransferDialog open onClose={vi.fn()} />);
    expect(screen.getByRole("combobox", { name: /protocol/i })).toBe(
      screen.getByTestId("transfer-protocol"),
    );
  });
});

describe("tabbables()", () => {
  it("skips what a browser would skip, so the trap's edges are the real edges", () => {
    render(
      <div data-testid="root">
        <button>first</button>
        <button disabled>disabled</button>
        <button tabIndex={-1}>negative</button>
        <div hidden>
          <button>hidden</button>
        </div>
        <div style={{ display: "none" }}>
          <button>display none</button>
        </div>
        <details>
          <summary>more</summary>
          <button>inside closed details</button>
        </details>
        <input type="radio" name="g" value="a" />
        <input type="radio" name="g" value="b" defaultChecked />
        <input type="hidden" />
        <button>last</button>
      </div>,
    );
    const names = tabbables(screen.getByTestId("root")).map(
      (el) => el.textContent || (el as HTMLInputElement).value,
    );
    expect(names).toEqual(["first", "more", "b", "last"]);
  });
});
