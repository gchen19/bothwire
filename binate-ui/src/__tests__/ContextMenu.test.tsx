import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import ContextMenu from "../components/ContextMenu";

describe("ContextMenu", () => {
  it("renders menu items", () => {
    render(
      <ContextMenu
        items={[
          { label: "Save as Profile", onClick: () => {} },
          { label: "Close", onClick: () => {} },
        ]}
        position={{ x: 100, y: 200 }}
        onClose={() => {}}
      />
    );
    expect(screen.getByText("Save as Profile")).toBeInTheDocument();
    expect(screen.getByText("Close")).toBeInTheDocument();
  });

  it("calls onClick and onClose when item clicked", () => {
    const onClick = vi.fn();
    const onClose = vi.fn();
    render(
      <ContextMenu
        items={[{ label: "Close", onClick }]}
        position={{ x: 0, y: 0 }}
        onClose={onClose}
      />
    );
    fireEvent.click(screen.getByText("Close"));
    expect(onClick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("closes on outside click", () => {
    const onClose = vi.fn();
    render(
      <div>
        <div data-testid="outside">Outside</div>
        <ContextMenu
          items={[{ label: "Item", onClick: () => {} }]}
          position={{ x: 0, y: 0 }}
          onClose={onClose}
        />
      </div>
    );
    fireEvent.mouseDown(screen.getByTestId("outside"));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("closes on Escape key", () => {
    const onClose = vi.fn();
    render(
      <ContextMenu
        items={[{ label: "Item", onClick: () => {} }]}
        position={{ x: 0, y: 0 }}
        onClose={onClose}
      />
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
  });
});
