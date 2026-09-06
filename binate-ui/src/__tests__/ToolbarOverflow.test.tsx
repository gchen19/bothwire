// The overflow is where gh #239 puts controls it takes out of the row, so its
// keyboard behaviour is load-bearing: a control moved into a menu that only a
// mouse can open has been removed, not relocated.

import { describe, it, expect } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import ToolbarOverflow, { ToolbarOverflowRow } from "../components/ToolbarOverflow";

function renderMenu() {
  return render(
    <ToolbarOverflow>
      <ToolbarOverflowRow label="Line ending" htmlFor="le">
        <select id="le" data-testid="le">
          <option value="raw">Raw</option>
        </select>
      </ToolbarOverflowRow>
      <button data-testid="action">Send File</button>
    </ToolbarOverflow>,
  );
}

describe("ToolbarOverflow", () => {
  it("is closed until asked, and says so", () => {
    renderMenu();
    const trigger = screen.getByTestId("toolbar-overflow");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("toolbar-overflow-panel")).toBeNull();
  });

  it("opens on click and moves focus to the first control", async () => {
    renderMenu();
    fireEvent.click(screen.getByTestId("toolbar-overflow"));
    await waitFor(() => expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument());
    // Without this the panel opens "somewhere else" for a keyboard user: focus
    // stays on the trigger and Tab walks past the panel into the rest of the page.
    expect(document.activeElement).toBe(screen.getByTestId("le"));
    expect(screen.getByTestId("toolbar-overflow")).toHaveAttribute("aria-expanded", "true");
  });

  it("closes on Escape and gives focus back to the trigger", async () => {
    renderMenu();
    const trigger = screen.getByTestId("toolbar-overflow");
    fireEvent.click(trigger);
    await waitFor(() => expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument());

    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("toolbar-overflow-panel")).toBeNull());
    // Returning focus is the half that is easy to forget; without it Escape
    // drops the user at the top of the document.
    expect(document.activeElement).toBe(trigger);
  });

  it("closes on an outside click without stealing focus back", async () => {
    renderMenu();
    fireEvent.click(screen.getByTestId("toolbar-overflow"));
    await waitFor(() => expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument());

    fireEvent.mouseDown(document.body);
    await waitFor(() => expect(screen.queryByTestId("toolbar-overflow-panel")).toBeNull());
    expect(document.activeElement).not.toBe(screen.getByTestId("toolbar-overflow"));
  });

  it("stays open while the user works inside it", async () => {
    renderMenu();
    fireEvent.click(screen.getByTestId("toolbar-overflow"));
    await waitFor(() => expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument());
    fireEvent.mouseDown(screen.getByTestId("le"));
    expect(screen.getByTestId("toolbar-overflow-panel")).toBeInTheDocument();
  });

  it("names the panel, so it is not an anonymous dialog", () => {
    renderMenu();
    fireEvent.click(screen.getByTestId("toolbar-overflow"));
    const panel = screen.getByTestId("toolbar-overflow-panel");
    expect(panel).toHaveAttribute("role", "dialog");
    expect(panel.getAttribute("aria-label")).toBe("More controls");
    // A `<select>` announced as a menuitem loses its combobox semantics, which
    // is why this is a dialog rather than a menu.
    expect(panel.querySelector('[role="menuitem"]')).toBeNull();
  });
});
