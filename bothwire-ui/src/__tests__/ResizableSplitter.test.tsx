import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import ResizableSplitter from "../components/ResizableSplitter";

describe("ResizableSplitter", () => {
  it("renders two children panes", () => {
    render(
      <ResizableSplitter>
        <div data-testid="child-a">Pane A</div>
        <div data-testid="child-b">Pane B</div>
      </ResizableSplitter>
    );

    expect(screen.getByTestId("child-a")).toBeInTheDocument();
    expect(screen.getByTestId("child-b")).toBeInTheDocument();
  });

  it("renders a drag handle", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    expect(screen.getByTestId("splitter-handle")).toBeInTheDocument();
  });

  it("renders with horizontal direction by default", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const container = screen.getByTestId("resizable-splitter");
    expect(container.classList.contains("resizable-splitter--horizontal")).toBe(true);
  });

  it("renders with vertical direction when specified", () => {
    render(
      <ResizableSplitter direction="vertical">
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const container = screen.getByTestId("resizable-splitter");
    expect(container.classList.contains("resizable-splitter--vertical")).toBe(true);
  });

  // Pointer events, not mouse events (gh #238): the same handler now covers
  // touch and pen. Real engines synthesise pointer events for mouse input, and
  // the pane-overflow E2E spec drags a real divider in WebKitGTK, which is what
  // proves that end of it.
  it("applies dragging class on pointerdown", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const handle = screen.getByTestId("splitter-handle");
    fireEvent.pointerDown(handle);
    expect(handle.classList.contains("resizable-splitter__handle--dragging")).toBe(true);
  });

  it("removes dragging class on pointerup", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const handle = screen.getByTestId("splitter-handle");
    fireEvent.pointerDown(handle);
    expect(handle.classList.contains("resizable-splitter__handle--dragging")).toBe(true);

    fireEvent.pointerUp(document);
    expect(handle.classList.contains("resizable-splitter__handle--dragging")).toBe(false);
  });

  it("applies defaultFirstPaneSize as initial flex-basis", () => {
    render(
      <ResizableSplitter defaultFirstPaneSize={300}>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const firstPane = screen.getByTestId("splitter-pane-first");
    expect(firstPane.style.flexBasis).toBe("300px");
    expect(firstPane.style.flexGrow).toBe("0");
  });

  it("uses flex: 1 when no defaultFirstPaneSize is set", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const firstPane = screen.getByTestId("splitter-pane-first");
    // Browser normalizes flex: 1 to "1 1 0%"
    expect(firstPane.style.flex).toContain("1");
  });
});

// ── Accessibility, keyboard and persistence (gh #238) ────────────────────────
//
// Before this, no pane boundary in the app could be touched without a mouse:
// the divider had no role, no focus, and `onMouseDown` as its only handler.

describe("ResizableSplitter: accessibility (gh #238)", () => {
  /** jsdom reports 0 for every box, so the container needs a real size. */
  function renderSized(props: Record<string, unknown> = {}) {
    const utils = render(
      <ResizableSplitter {...props}>
        <div>first</div>
        <div>second</div>
      </ResizableSplitter>,
    );
    const container = utils.container.querySelector(".resizable-splitter") as HTMLElement;
    vi.spyOn(container, "getBoundingClientRect").mockReturnValue({
      x: 0, y: 0, top: 0, left: 0, right: 1000, bottom: 600,
      width: 1000, height: 600, toJSON: () => ({}),
    } as DOMRect);
    return utils;
  }

  it("exposes the divider as a focusable separator", () => {
    renderSized();
    const handle = screen.getByTestId("splitter-handle");
    expect(handle).toHaveAttribute("role", "separator");
    expect(handle).toHaveAttribute("tabindex", "0");
    // A vertical *line* splitting left|right is `aria-orientation="vertical"`.
    expect(handle).toHaveAttribute("aria-orientation", "vertical");
    expect(handle).toHaveAttribute("aria-valuemin", "0");
    expect(handle).toHaveAttribute("aria-valuemax", "100");
    expect(handle).toHaveAttribute("aria-valuenow");
  });

  it("carries the caller's accessible name", () => {
    renderSized({ label: "Terminal and panels" });
    expect(screen.getByTestId("splitter-handle")).toHaveAttribute(
      "aria-label",
      "Terminal and panels",
    );
  });

  it("moves with the arrow keys and reports the new position", () => {
    const onResize = vi.fn();
    renderSized({ firstPaneSize: 500, onResize });
    const handle = screen.getByTestId("splitter-handle");

    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(onResize).toHaveBeenLastCalledWith(516);
    fireEvent.keyDown(handle, { key: "ArrowLeft" });
    expect(onResize).toHaveBeenLastCalledWith(484);
    // Shift crosses a pane quickly rather than needing a held key.
    fireEvent.keyDown(handle, { key: "ArrowRight", shiftKey: true });
    expect(onResize).toHaveBeenLastCalledWith(596);
  });

  it("Home and End go to the extremes, clamped to the pane minimums", () => {
    const onResize = vi.fn();
    renderSized({ firstPaneSize: 500, onResize, minFirstPane: 200, minSecondPane: 160 });
    const handle = screen.getByTestId("splitter-handle");

    fireEvent.keyDown(handle, { key: "Home" });
    expect(onResize).toHaveBeenLastCalledWith(200);
    fireEvent.keyDown(handle, { key: "End" });
    expect(onResize).toHaveBeenLastCalledWith(1000 - 160 - 4);
  });

  it("uses Up/Down for a vertical split", () => {
    const onResize = vi.fn();
    renderSized({ direction: "vertical", firstPaneSize: 300, onResize });
    const handle = screen.getByTestId("splitter-handle");
    expect(handle).toHaveAttribute("aria-orientation", "horizontal");

    fireEvent.keyDown(handle, { key: "ArrowDown" });
    expect(onResize).toHaveBeenLastCalledWith(316);
    // Left/Right do nothing on a vertical split.
    onResize.mockClear();
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(onResize).not.toHaveBeenCalled();
  });

  it("keeps the first pane's DOM node when collapsed toggles", () => {
    const { rerender, container } = render(
      <ResizableSplitter collapsed={true}>
        <div data-testid="pane-content">first</div>
        <div>second</div>
      </ResizableSplitter>,
    );
    const before = screen.getByTestId("pane-content");
    expect(screen.queryByTestId("splitter-handle")).not.toBeInTheDocument();
    expect(screen.queryByTestId("splitter-pane-second")).not.toBeInTheDocument();

    rerender(
      <ResizableSplitter collapsed={false}>
        <div data-testid="pane-content">first</div>
        <div>second</div>
      </ResizableSplitter>,
    );
    // The whole point: App keeps this mounted so xterm's node never moves.
    expect(screen.getByTestId("pane-content")).toBe(before);
    expect(screen.getByTestId("splitter-handle")).toBeInTheDocument();
    expect(container).toBeTruthy();
  });

  // The script panel is the sized pane: dragging sets "how tall is the panel",
  // and a window resize must not change it.
  it("sizes the second pane when asked, inverting the drag coordinate", () => {
    const onResize = vi.fn();
    renderSized({ direction: "vertical", sizedPane: "second", firstPaneSize: 200, onResize });
    const handle = screen.getByTestId("splitter-handle");

    // The divider moves in the arrow's direction, so Down shrinks the bottom
    // (sized) pane and Up grows it — the controls are not inverted just because
    // the second pane is the one carrying the size.
    fireEvent.keyDown(handle, { key: "ArrowDown" });
    expect(onResize).toHaveBeenLastCalledWith(184);
    fireEvent.keyDown(handle, { key: "ArrowUp" });
    expect(onResize).toHaveBeenLastCalledWith(216);
  });

  it("puts the explicit size on the pane that owns it", () => {
    renderSized({ sizedPane: "second", firstPaneSize: 250 });
    const second = screen.getByTestId("splitter-pane-second");
    expect(second).toHaveStyle({ flexBasis: "250px" });
    expect(screen.getByTestId("splitter-pane-first")).toHaveStyle({ flexGrow: "1" });
  });

  it("clamps a caller-supplied size to the pane minimums", () => {
    const onResize = vi.fn();
    renderSized({ firstPaneSize: 500, onResize, minFirstPane: 300, minSecondPane: 300 });
    const handle = screen.getByTestId("splitter-handle");
    // 300 - 96 would be 204, below the 300px floor.
    fireEvent.keyDown(handle, { key: "ArrowLeft", shiftKey: true });
    expect(onResize).toHaveBeenLastCalledWith(404);
    fireEvent.keyDown(handle, { key: "Home" });
    expect(onResize).toHaveBeenLastCalledWith(300);
  });
});
