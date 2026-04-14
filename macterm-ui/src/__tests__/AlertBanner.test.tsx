import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import AlertBanner from "../components/AlertBanner";

describe("AlertBanner", () => {
  it("renders the message", () => {
    render(<AlertBanner message="Test alert" severity="info" onDismiss={() => {}} />);
    expect(screen.getByText("Test alert")).toBeInTheDocument();
  });

  it("renders with info severity", () => {
    render(<AlertBanner message="Info" severity="info" onDismiss={() => {}} />);
    expect(screen.getByTestId("alert-banner").dataset.severity).toBe("info");
  });

  it("renders with warning severity", () => {
    render(<AlertBanner message="Warn" severity="warning" onDismiss={() => {}} />);
    expect(screen.getByTestId("alert-banner").dataset.severity).toBe("warning");
  });

  it("renders with error severity", () => {
    render(<AlertBanner message="Err" severity="error" onDismiss={() => {}} />);
    expect(screen.getByTestId("alert-banner").dataset.severity).toBe("error");
  });

  it("calls onDismiss when dismiss button clicked", () => {
    const onDismiss = vi.fn();
    render(<AlertBanner message="Test" severity="info" onDismiss={onDismiss} />);
    fireEvent.click(screen.getByTestId("alert-banner-dismiss"));
    expect(onDismiss).toHaveBeenCalledOnce();
  });
});
