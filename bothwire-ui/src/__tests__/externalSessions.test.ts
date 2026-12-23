import { describe, it, expect } from "vitest";
import {
  isExternalSession,
  describeExternalOwner,
  toExternalSessionInfo,
  mergeExternalSessions,
  type ExternalSessionRow,
} from "../utils/externalSessions";
import { reconcileSessions, isClientOnlySession } from "../utils/sessions";
import type { SessionInfo } from "../components/Sidebar";

const row = (over: Partial<ExternalSessionRow> = {}): ExternalSessionRow => ({
  id: "9f1c8f8e-0000-4000-8000-000000000001",
  socket: "/tmp/bothwire-9f1c8f8e-0000-4000-8000-000000000001.sock",
  port: "/dev/ttyUSB0",
  connected: true,
  host: "direct",
  pid: 4242,
  bytes_sent: 12,
  bytes_received: 34,
  clients: 0,
  unresponsive: false,
  // Required by ExternalSessionRow and previously omitted here, so every row
  // this suite built was missing the field gh #220's take-control gating
  // reads. Nothing caught it because test files were not typechecked (gh #249).
  run_active: false,
  ...over,
});

const local = (id: string, over: Partial<SessionInfo> = {}): SessionInfo => ({
  id,
  sessionType: "serial",
  portName: "/dev/ttyUSB1",
  baudRate: 115200,
  connected: true,
  ...over,
});

describe("external session rows (gh #186)", () => {
  it("marks discovered rows as external and carries the owner through", () => {
    const info = toExternalSessionInfo(row());
    expect(isExternalSession(info)).toBe(true);
    expect(info.portName).toBe("/dev/ttyUSB0");
    expect(info.externalHost).toBe("direct");
    expect(info.externalPid).toBe(4242);
    expect(info.bytesReceived).toBe(34);
  });

  it("names the owner in the subtitle, including the pid to go find", () => {
    expect(describeExternalOwner(row())).toBe("headless · pid 4242");
    expect(describeExternalOwner(row({ host: "gui", pid: 77 }))).toBe("another window · pid 77");
    expect(describeExternalOwner(row({ host: "direct", pid: null }))).toBe("headless");
  });

  it("keeps a rename across sweeps", () => {
    const previous = toExternalSessionInfo(row());
    previous.customName = "bench rig";
    const refreshed = toExternalSessionInfo(row({ bytes_received: 99 }), previous);
    expect(refreshed.customName).toBe("bench rig");
    expect(refreshed.bytesReceived).toBe(99);
  });

  it("replaces external rows without touching locally-owned ones", () => {
    const current = [local("a"), toExternalSessionInfo(row())];
    const merged = mergeExternalSessions(current, [row({ bytes_sent: 500 })]);
    expect(merged).toHaveLength(2);
    expect(merged[0].id).toBe("a");
    expect(merged[1].bytesSent).toBe(500);
  });

  /** "It disappears when that process exits" — criterion 2 on the issue. */
  it("drops an external row once the sweep stops returning it", () => {
    const current = [local("a"), toExternalSessionInfo(row())];
    const merged = mergeExternalSessions(current, []);
    expect(merged.map((s) => s.id)).toEqual(["a"]);
  });

  /**
   * The backend's `list_sessions` can never contain an external session, so a
   * reconcile must not read its absence as "closed elsewhere" and drop the row
   * — that would make external sessions flicker in and out on every
   * `sessions-changed` event.
   */
  it("survives a backend reconcile that doesn't know about it", () => {
    const external = toExternalSessionInfo(row());
    expect(isClientOnlySession(external)).toBe(true);

    const reconciled = reconcileSessions([local("a"), external], [
      { id: "a", sessionType: "serial", port: "/dev/ttyUSB1", baud: 115200, connected: true },
    ]);
    expect(reconciled.map((s) => s.id)).toEqual(["a", external.id]);
  });

  it("keeps an unresponsive session visible rather than hiding it", () => {
    const info = toExternalSessionInfo(row({ unresponsive: true, connected: false, port: "" }));
    expect(info.unresponsive).toBe(true);
    // No port reported, so the id is the only identifying string left.
    expect(info.portName).toBe(info.id);
  });
});
