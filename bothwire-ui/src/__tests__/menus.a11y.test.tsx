// Menus, popovers and session lists, operated from the keyboard alone (gh #322).
//
// Every interaction below is a key press. Where a test needs a starting point
// it focuses an element directly — the equivalent of having Tabbed there — and
// nothing is ever clicked: a click would pass whether or not the keyboard path
// exists, which is exactly how these went untested.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { useRef, useState } from "react";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import ToolbarOverflow, { ToolbarOverflowRow } from "../components/ToolbarOverflow";
import ContextMenu from "../components/ContextMenu";
import Sidebar, { type SessionInfo } from "../components/Sidebar";
import TabStrip from "../components/TabStrip";
import MacroList from "../components/MacroList";

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(invoke).mockResolvedValue([] as never);
});

const SESSIONS: SessionInfo[] = [
  { id: "s1", portName: "/dev/ttyUSB0", baudRate: 115200, connected: true, sessionType: "serial" },
  { id: "s2", portName: "/dev/ttyACM0", baudRate: 9600, connected: true, sessionType: "serial" },
];

describe("toolbar overflow (⋯)", () => {
  function Overflow() {
    return (
      <>
        <ToolbarOverflow>
          <ToolbarOverflowRow label="Font size">
            <button aria-label="Smaller">-</button>
            <button aria-label="Larger">+</button>
          </ToolbarOverflowRow>
          <ToolbarOverflowRow label="Line ending" htmlFor="le">
            <select id="le">
              <option>raw</option>
            </select>
          </ToolbarOverflowRow>
        </ToolbarOverflow>
        <button>after</button>
      </>
    );
  }

  it.each([
    ["Enter", "{Enter}"],
    ["Space", " "],
    ["ArrowDown", "{ArrowDown}"],
  ])("opens from %s and moves focus to the first control", async (_name, key) => {
    const user = userEvent.setup();
    render(<Overflow />);
    await user.tab();
    const trigger = screen.getByRole("button", { name: "More controls" });
    expect(trigger).toHaveFocus();
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    await user.keyboard(key);
    const panel = await screen.findByRole("dialog", { name: "More controls" });
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(within(panel).getByRole("button", { name: "Smaller" })).toHaveFocus();
  });

  it("walks its controls with Tab, and Escape returns focus to the trigger", async () => {
    const user = userEvent.setup();
    render(<Overflow />);
    await user.tab();
    await user.keyboard("{Enter}");
    await user.tab();
    expect(screen.getByRole("button", { name: "Larger" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("combobox", { name: "Line ending" })).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "More controls" })).toHaveFocus();
  });
});

describe("ContextMenu", () => {
  function WithOpener({ onPick = vi.fn() }: { onPick?: (label: string) => void }) {
    const [open, setOpen] = useState(false);
    return (
      <>
        <button onKeyDown={(e) => e.key === "F10" && e.shiftKey && setOpen(true)}>row</button>
        {open && (
          <ContextMenu
            label="Session"
            position={{ x: 0, y: 0 }}
            onClose={() => setOpen(false)}
            items={["Rename", "Save as profile", "Close"].map((label) => ({
              label,
              onClick: () => onPick(label),
            }))}
          />
        )}
      </>
    );
  }

  async function openMenu(user: ReturnType<typeof userEvent.setup>) {
    await user.tab();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    return screen.getByRole("menu", { name: "Session" });
  }

  it("is a menu of menuitems with focus on the first", async () => {
    const user = userEvent.setup();
    render(<WithOpener />);
    const menu = await openMenu(user);
    const items = within(menu).getAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual(["Rename", "Save as profile", "Close"]);
    expect(items[0]).toHaveFocus();
  });

  it("moves between items with the arrow keys, wrapping, and Home/End", async () => {
    const user = userEvent.setup();
    render(<WithOpener />);
    const menu = await openMenu(user);
    const [first, second, third] = within(menu).getAllByRole("menuitem");

    await user.keyboard("{ArrowDown}");
    expect(second).toHaveFocus();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(first).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(third).toHaveFocus();
    await user.keyboard("{Home}");
    expect(first).toHaveFocus();
    await user.keyboard("{End}");
    expect(third).toHaveFocus();
  });

  it.each([
    ["Enter", "{Enter}"],
    ["Space", " "],
  ])("activates the focused item with %s", async (_name, key) => {
    const user = userEvent.setup();
    const onPick = vi.fn();
    render(<WithOpener onPick={onPick} />);
    await openMenu(user);
    await user.keyboard("{ArrowDown}");
    await user.keyboard(key);
    expect(onPick).toHaveBeenCalledWith("Save as profile");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it.each([
    ["Escape", "{Escape}"],
    ["Tab", "{Tab}"],
  ])("closes on %s and gives focus back to the opener", async (_name, key) => {
    const user = userEvent.setup();
    render(<WithOpener />);
    await openMenu(user);
    await user.keyboard(key);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "row" })).toHaveFocus();
  });
});

describe("Sidebar session rows", () => {
  const props = () => ({
    sessions: SESSIONS,
    selectedSessionId: "s1",
    onSelectSession: vi.fn(),
    onCloseSession: vi.fn(),
    onNewConnection: vi.fn(),
  });

  it("are Tab stops — the list was unreachable without a pointer", async () => {
    const user = userEvent.setup();
    const p = props();
    render(<Sidebar {...p} />);
    await user.tab(); // New Connection
    await user.tab();
    expect(screen.getByTestId("sidebar-session-s1")).toHaveFocus();
    expect(screen.getByTestId("sidebar-session-s1")).toHaveAttribute("aria-current", "true");
    await user.tab(); // its close button, named for a screen reader
    expect(screen.getByTestId("sidebar-close-s1")).toHaveFocus();
    expect(screen.getAllByRole("button", { name: "Close session" })).toContain(
      screen.getByTestId("sidebar-close-s1"),
    );
    await user.tab();
    expect(screen.getByTestId("sidebar-session-s2")).toHaveFocus();
  });

  it.each([
    ["Enter", "{Enter}"],
    ["Space", " "],
  ])("select a session with %s", async (_name, key) => {
    const user = userEvent.setup();
    const p = props();
    render(<Sidebar {...p} />);
    screen.getByTestId("sidebar-session-s2").focus();
    await user.keyboard(key);
    expect(p.onSelectSession).toHaveBeenCalledWith("s2");
  });

  it("Enter on a row's close button closes, and does not also select", async () => {
    const user = userEvent.setup();
    const p = props();
    render(<Sidebar {...p} />);
    screen.getByTestId("sidebar-close-s2").focus();
    await user.keyboard("{Enter}");
    expect(p.onCloseSession).toHaveBeenCalledWith("s2");
    expect(p.onSelectSession).not.toHaveBeenCalled();
  });

  it.each([
    ["Shift+F10", "{Shift>}{F10}{/Shift}"],
    ["the Menu key", "{ContextMenu}"],
  ])("open the context menu with %s, and its items work from the keyboard", async (_name, key) => {
    const user = userEvent.setup();
    const p = props();
    render(<Sidebar {...p} />);
    const row = screen.getByTestId("sidebar-session-s2");
    row.focus();
    await user.keyboard(key);
    const menu = screen.getByRole("menu", { name: "/dev/ttyACM0" });
    expect(within(menu).getAllByRole("menuitem")[0]).toHaveFocus();

    await user.keyboard("{End}{Enter}");
    expect(p.onCloseSession).toHaveBeenCalledWith("s2");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("Escape from the menu returns focus to the row", async () => {
    const user = userEvent.setup();
    render(<Sidebar {...props()} />);
    const row = screen.getByTestId("sidebar-session-s1");
    row.focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    await user.keyboard("{Escape}");
    expect(row).toHaveFocus();
  });

  it("rail buttons open the context menu from the keyboard too", async () => {
    const user = userEvent.setup();
    render(<Sidebar {...props()} mode="rail" />);
    screen.getByTestId("rail-session-s1").focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    expect(screen.getByRole("menu")).toBeInTheDocument();
  });
});

describe("Sidebar resizer", () => {
  it("is a focusable separator the arrow keys resize, persisting each step", async () => {
    const user = userEvent.setup();
    const onResize = vi.fn();
    const onResizeCommit = vi.fn();
    render(
      <Sidebar
        sessions={[]}
        selectedSessionId={null}
        onSelectSession={vi.fn()}
        onCloseSession={vi.fn()}
        onNewConnection={vi.fn()}
        width={220}
        onResize={onResize}
        onResizeCommit={onResizeCommit}
      />,
    );
    const sep = screen.getByRole("separator", { name: /resize the sessions pane/i });
    expect(sep).toHaveAttribute("tabindex", "0");
    expect(sep).toHaveAttribute("aria-valuenow", "220");
    sep.focus();

    await user.keyboard("{ArrowRight}");
    expect(onResize).toHaveBeenLastCalledWith(236);
    expect(onResizeCommit).toHaveBeenLastCalledWith(236);
    await user.keyboard("{ArrowLeft}");
    expect(onResize).toHaveBeenLastCalledWith(204);
    await user.keyboard("{Shift>}{ArrowRight}{/Shift}");
    expect(onResize).toHaveBeenLastCalledWith(316);
    await user.keyboard("{End}");
    expect(onResizeCommit).toHaveBeenLastCalledWith(400);
    await user.keyboard("{Home}");
    expect(onResizeCommit).toHaveBeenLastCalledWith(160);
  });
});

describe("TabStrip tabs", () => {
  const props = () => ({
    sessions: SESSIONS,
    selectedSessionId: "s1",
    onSelectSession: vi.fn(),
    onCloseSession: vi.fn(),
    onNewConnection: vi.fn(),
    onRenameSession: vi.fn(),
  });

  it("are Tab stops that Enter selects", async () => {
    const user = userEvent.setup();
    const p = props();
    render(<TabStrip {...p} />);
    await user.tab();
    expect(screen.getByTestId("tab-s1")).toHaveFocus();
    await user.tab(); // close
    await user.tab();
    expect(screen.getByTestId("tab-s2")).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(p.onSelectSession).toHaveBeenCalledWith("s2");
  });

  it("F2 renames — the double-click's keyboard equivalent", async () => {
    const user = userEvent.setup();
    const p = props();
    render(<TabStrip {...p} />);
    screen.getByTestId("tab-s2").focus();
    await user.keyboard("{F2}");
    const input = screen.getByTestId("tab-rename-input-s2");
    await waitFor(() => expect(input).toHaveFocus());
    await user.keyboard("{Control>}a{/Control}bench{Enter}");
    expect(p.onRenameSession).toHaveBeenCalledWith("s2", "bench");
  });

  it("Shift+F10 opens the tab's menu, whose items work from the keyboard", async () => {
    const user = userEvent.setup();
    const p = props();
    render(<TabStrip {...p} />);
    screen.getByTestId("tab-s1").focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    const menu = screen.getByRole("menu", { name: "/dev/ttyUSB0" });
    expect(within(menu).getByRole("menuitem", { name: "Rename" })).toHaveFocus();
    await user.keyboard("{End}{Enter}");
    expect(p.onCloseSession).toHaveBeenCalledWith("s1");
  });

  it("names its icon-only buttons", () => {
    render(<TabStrip {...props()} />);
    expect(screen.getAllByRole("button", { name: "Close session" })).toHaveLength(2);
    expect(screen.getByRole("button", { name: "New Connection" })).toBeInTheDocument();
  });
});

describe("Macro list popover", () => {
  function Macros() {
    const [open, setOpen] = useState(false);
    const anchor = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={anchor} onClick={() => setOpen((v) => !v)} aria-expanded={open}>
          Macros
        </button>
        <MacroList
          open={open}
          onClose={() => setOpen(false)}
          onEditMacros={vi.fn()}
          anchorRef={anchor}
        />
      </>
    );
  }

  it("moves focus in on open and Escape returns it to the toolbar button", async () => {
    const user = userEvent.setup();
    render(<Macros />);
    await user.tab();
    await user.keyboard("{Enter}");
    const popover = await screen.findByRole("dialog", { name: "Macros" });
    expect(popover.contains(document.activeElement)).toBe(true);

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Macros" })).toHaveFocus();
  });
});
