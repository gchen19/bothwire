import { describe, it, expect } from "vitest";
import {
  reconcileSessions,
  resolveSelection,
  upsertSession,
  isClientOnlySession,
  type BackendSession,
} from "../utils/sessions";
import type { SessionInfo } from "../components/Sidebar";

const serial = (id: string, over: Partial<SessionInfo> = {}): SessionInfo => ({
  id,
  sessionType: "serial",
  portName: "/dev/ttyUSB0",
  baudRate: 115200,
  connected: true,
  ...over,
});

const row = (id: string, over: Partial<BackendSession> = {}): BackendSession => ({
  id,
  sessionType: "serial",
  name: "/dev/ttyUSB0",
  port: "/dev/ttyUSB0",
  baud: 115200,
  connected: true,
  ...over,
});

describe("reconcileSessions", () => {
  it("adopts a session the UI has never seen (CLI/MCP created)", () => {
    const merged = reconcileSessions([], [row("cli-1")]);
    expect(merged).toHaveLength(1);
    expect(merged[0]).toMatchObject({
      id: "cli-1",
      sessionType: "serial",
      portName: "/dev/ttyUSB0",
      baudRate: 115200,
      connected: true,
    });
  });

  it("hydrates a full list into an empty UI (fresh window / reload)", () => {
    const merged = reconcileSessions([], [row("a"), row("b"), row("c")]);
    expect(merged.map((s) => s.id)).toEqual(["a", "b", "c"]);
  });

  it("drops a session closed elsewhere", () => {
    const merged = reconcileSessions([serial("a"), serial("b")], [row("a")]);
    expect(merged.map((s) => s.id)).toEqual(["a"]);
  });

  it("takes connection state from the backend", () => {
    const merged = reconcileSessions(
      [serial("a", { connected: true })],
      [row("a", { connected: false })]
    );
    expect(merged[0].connected).toBe(false);
  });

  it("preserves a rename, which exists only in the UI", () => {
    const merged = reconcileSessions(
      [serial("a", { customName: "Sensor Board" })],
      [row("a")]
    );
    expect(merged[0].customName).toBe("Sensor Board");
  });

  it("keeps router pseudo-sessions the backend never lists", () => {
    const router: SessionInfo = {
      id: "router-123",
      sessionType: "router",
      portName: "ttyUSB0 ↔ ttyUSB1",
      baudRate: 115200,
      connected: true,
    };
    const merged = reconcileSessions([router, serial("a")], [row("a")]);
    expect(merged.map((s) => s.id)).toEqual(["router-123", "a"]);
  });

  it("does not reshuffle existing rows when adopting a new one", () => {
    const merged = reconcileSessions(
      [serial("a"), serial("b")],
      [row("b"), row("new"), row("a")]
    );
    expect(merged.map((s) => s.id)).toEqual(["a", "b", "new"]);
  });

  it("is idempotent", () => {
    const rows = [row("a"), row("b")];
    const once = reconcileSessions([], rows);
    expect(reconcileSessions(once, rows)).toEqual(once);
  });

  it("empties the list when the backend reports no sessions", () => {
    expect(reconcileSessions([serial("a")], [])).toEqual([]);
  });

  it("falls back sanely on a sparse backend row", () => {
    const merged = reconcileSessions([], [{ id: "bare" }]);
    expect(merged[0]).toMatchObject({
      id: "bare",
      sessionType: "serial",
      portName: "",
      baudRate: 115200,
      connected: false,
    });
  });
});

describe("the folder of a session (gh #445)", () => {
  const folder = { path: "/tmp", label: "/tmp" };

  it("is always the backend's", () => {
    const listed = reconcileSessions([], [row("a", { sessionType: "shell", folder })]);
    expect(listed[0].folder).toEqual(folder);
    const moved = { path: "/etc", label: "/etc" };
    const next = reconcileSessions(listed, [row("a", { sessionType: "shell", folder: moved })]);
    expect(next[0].folder).toEqual(moved);
  });

  it("survives the connect that resolves after the list came", () => {
    const listed = [serial("a", { sessionType: "shell", folder })];
    expect(upsertSession(listed, serial("a", { sessionType: "shell" }))[0].folder).toEqual(folder);
  });
});

describe("upsertSession", () => {
  it("appends a session that is not listed", () => {
    expect(upsertSession([serial("a")], serial("b")).map((s) => s.id)).toEqual([
      "a",
      "b",
    ]);
  });

  it("does not duplicate when the reconcile already adopted it", () => {
    // The backend emits sessions-changed from inside its create path, so the
    // event can beat the connect() invoke resolving.
    const afterEvent = reconcileSessions([], [row("a")]);
    const merged = upsertSession(afterEvent, serial("a", { portName: "/dev/ttyACM0" }));
    expect(merged).toHaveLength(1);
    expect(merged[0].portName).toBe("/dev/ttyACM0");
  });

  it("does not clobber a rename when updating in place", () => {
    const existing = [serial("a", { customName: "Sensor Board" })];
    expect(upsertSession(existing, serial("a")).at(0)?.customName).toBe(
      "Sensor Board"
    );
  });
});

describe("resolveSelection", () => {
  it("keeps a selection that survived", () => {
    expect(resolveSelection([serial("a"), serial("b")], "b")).toBe("b");
  });

  it("falls back to the first session when the selection vanished", () => {
    expect(resolveSelection([serial("a")], "gone")).toBe("a");
  });

  it("clears the selection when nothing is left", () => {
    expect(resolveSelection([], "a")).toBeNull();
  });

  it("selects the first session when nothing was selected", () => {
    expect(resolveSelection([serial("a")], null)).toBe("a");
  });
});

describe("isClientOnlySession", () => {
  it("recognises router sessions by type and by id", () => {
    expect(isClientOnlySession({ id: "router-1", sessionType: "router" })).toBe(true);
    expect(isClientOnlySession({ id: "router-1", sessionType: undefined })).toBe(true);
  });

  it("treats backend session types as backend-owned", () => {
    expect(isClientOnlySession({ id: "uuid", sessionType: "serial" })).toBe(false);
    expect(isClientOnlySession({ id: "uuid", sessionType: "shell" })).toBe(false);
  });
});
