import { describe, it, expect } from "vitest";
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

  it("applies dragging class on mousedown", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const handle = screen.getByTestId("splitter-handle");
    fireEvent.mouseDown(handle);
    expect(handle.classList.contains("resizable-splitter__handle--dragging")).toBe(true);
  });

  it("removes dragging class on mouseup", () => {
    render(
      <ResizableSplitter>
        <div>A</div>
        <div>B</div>
      </ResizableSplitter>
    );

    const handle = screen.getByTestId("splitter-handle");
    fireEvent.mouseDown(handle);
    expect(handle.classList.contains("resizable-splitter__handle--dragging")).toBe(true);

    fireEvent.mouseUp(document);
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
