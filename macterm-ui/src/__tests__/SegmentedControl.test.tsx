import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import SegmentedControl from "../components/SegmentedControl";

const options = [
  { value: "all", label: "Both" },
  { value: "a2b", label: "A→B" },
  { value: "b2a", label: "B→A" },
];

describe("SegmentedControl", () => {
  it("renders all options", () => {
    render(<SegmentedControl options={options} value="all" onChange={() => {}} />);
    expect(screen.getByText("Both")).toBeInTheDocument();
    expect(screen.getByText("A→B")).toBeInTheDocument();
    expect(screen.getByText("B→A")).toBeInTheDocument();
  });

  it("marks the active option", () => {
    render(<SegmentedControl options={options} value="a2b" onChange={() => {}} />);
    expect(screen.getByTestId("segment-a2b").classList.contains("active")).toBe(true);
    expect(screen.getByTestId("segment-all").classList.contains("active")).toBe(false);
  });

  it("calls onChange when clicked", () => {
    const onChange = vi.fn();
    render(<SegmentedControl options={options} value="all" onChange={onChange} />);
    fireEvent.click(screen.getByText("B→A"));
    expect(onChange).toHaveBeenCalledWith("b2a");
  });
});
