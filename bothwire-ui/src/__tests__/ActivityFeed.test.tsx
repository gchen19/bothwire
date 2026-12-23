import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import ActivityFeed, { formatActivityTime, type ActivityEntry } from "../components/ActivityFeed";
import { describeClient } from "../utils/externalSessions";

const entry = (over: Partial<ActivityEntry> = {}): ActivityEntry => ({
  timestamp: Date.parse("2026-08-16T12:03:11"),
  action: "send",
  client: "bothwire-mcp (pid 8421)",
  detail: "14 B",
  ok: true,
  ...over,
});

describe("ActivityFeed (gh #221)", () => {
  it("attributes each entry to a named client", () => {
    render(<ActivityFeed entries={[entry()]} />);
    const row = screen.getByTestId("activity-entry");
    expect(row).toHaveTextContent("bothwire-mcp (pid 8421)");
    expect(row).toHaveTextContent("send");
    expect(row).toHaveTextContent("14 B");
  });

  /** A refused command is the one worth spotting in a wall of successes. */
  it("marks failures", () => {
    render(
      <ActivityFeed entries={[entry({ ok: false, detail: "No serial connection" })]} />
    );
    const row = screen.getByTestId("activity-entry");
    expect(row).toHaveAttribute("data-ok", "false");
    expect(row).toHaveTextContent("No serial connection");
  });

  it("says so when nothing has happened", () => {
    render(<ActivityFeed entries={[]} />);
    expect(screen.queryByTestId("activity-entry")).not.toBeInTheDocument();
    expect(screen.getByTestId("activity-feed")).toHaveTextContent("Nothing recorded yet");
  });

  it("keeps entries in order, oldest first", () => {
    render(
      <ActivityFeed
        entries={[
          entry({ action: "attach", detail: null }),
          entry({ action: "send" }),
          entry({ action: "detach", detail: null }),
        ]}
      />
    );
    const actions = screen
      .getAllByTestId("activity-entry")
      .map((el) => el.textContent || "");
    expect(actions[0]).toContain("attach");
    expect(actions[2]).toContain("detach");
  });

  it("shows the time, which is what you're looking for", () => {
    expect(formatActivityTime(Date.parse("2026-08-16T09:05:07"))).toBe("09:05:07");
  });
});

describe("client identity rendering (gh #221)", () => {
  it("matches the backend's own labelling", () => {
    expect(describeClient({ id: 1, name: "bothwire-mcp", pid: 8421 })).toBe(
      "bothwire-mcp (pid 8421)"
    );
    expect(describeClient({ id: 2, name: "bothwire" })).toBe("bothwire");
    expect(describeClient({ id: 3, pid: 99 })).toBe("client 3 (pid 99)");
    // An anonymous client is still distinguishable from another anonymous one.
    expect(describeClient({ id: 4 })).toBe("client 4");
  });
});
