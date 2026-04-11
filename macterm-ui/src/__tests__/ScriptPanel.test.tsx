import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import ScriptPanel from "../components/ScriptPanel";

describe("ScriptPanel", () => {
  it("renders the script panel container", () => {
    render(<ScriptPanel />);
    expect(screen.getByTestId("script-panel")).toBeInTheDocument();
  });

  it("shows 'Open a script to edit' placeholder text", () => {
    render(<ScriptPanel />);
    expect(screen.getByText("Open a script to edit")).toBeInTheDocument();
  });

  it("has an Open button", () => {
    render(<ScriptPanel />);
    expect(screen.getByTestId("script-open-btn")).toBeInTheDocument();
    expect(screen.getByText("Open...")).toBeInTheDocument();
  });

  it("shows the Script title in toolbar", () => {
    render(<ScriptPanel />);
    expect(screen.getByText("Script")).toBeInTheDocument();
  });
});
