// The recents model (gh #240). The home screen's whole claim is "reconnecting is
// one click", and that rests on two things this file pins: a recent carries
// enough to rebuild the config that opened it, and the list stays short and
// free of duplicate rows for one device.

import { describe, it, expect } from "vitest";
import {
  MAX_RECENTS,
  configFromRecent,
  framingLabel,
  recentFromConfig,
  recentIdentity,
  withRecent,
  type RecentConnection,
} from "../recents";
import type { ConnectionConfig } from "../components/ConnectionDialog";

const serialConfig = (port: string, baud = 115200): ConnectionConfig => ({
  type: "serial",
  port,
  baud,
  dataBits: 8,
  stopBits: 1,
  parity: "none",
  flowControl: "none",
  host: "",
  sshPort: 22,
  username: "",
  identityFile: "",
});

describe("recentFromConfig", () => {
  it("captures everything needed to reopen a serial port", () => {
    const r = recentFromConfig(serialConfig("/dev/ttyUSB0", 57600))!;
    expect(r).toMatchObject({
      kind: "serial",
      label: "/dev/ttyUSB0",
      port: "/dev/ttyUSB0",
      baud_rate: 57600,
      data_bits: 8,
      stop_bits: 1,
      parity: "none",
      flow_control: "none",
    });
    expect(Date.parse(r.last_used)).not.toBeNaN();
  });

  it("labels an SSH connection the way a person would name it", () => {
    const r = recentFromConfig({
      ...serialConfig(""),
      type: "ssh",
      host: "raspberrypi",
      username: "pi",
      sshPort: 2222,
    })!;
    expect(r.label).toBe("pi@raspberrypi");
    expect(r).toMatchObject({ kind: "ssh", host: "raspberrypi", ssh_port: 2222 });
  });

  it("omits an empty identity file rather than storing a blank one", () => {
    const r = recentFromConfig({ ...serialConfig(""), type: "ssh", identityFile: "" })!;
    expect("identity_file" in r).toBe(false);
  });

  it("declines Modbus, which has no one-click path to offer", () => {
    // Modbus goes through its own panel, not `handleConnect`. A row for it
    // would be an offer the click cannot honour.
    expect(recentFromConfig({ ...serialConfig(""), type: "modbus" })).toBeNull();
  });

  it("round-trips back into a config the connect path accepts", () => {
    const original = serialConfig("/dev/ttyACM0", 9600);
    const back = configFromRecent(recentFromConfig(original)!);
    expect(back).toMatchObject({
      type: "serial",
      port: "/dev/ttyACM0",
      baud: 9600,
      dataBits: 8,
      parity: "none",
    });
  });
});

describe("recentIdentity", () => {
  it("treats one port as one entry regardless of speed", () => {
    // Reopening at a different baud should update the row, not add a second.
    expect(recentIdentity(recentFromConfig(serialConfig("/dev/ttyUSB0", 9600))!)).toBe(
      recentIdentity(recentFromConfig(serialConfig("/dev/ttyUSB0", 115200))!),
    );
  });

  it("separates different users on the same host", () => {
    const base = { ...serialConfig(""), type: "ssh" as const, host: "h" };
    expect(recentIdentity(recentFromConfig({ ...base, username: "pi" })!)).not.toBe(
      recentIdentity(recentFromConfig({ ...base, username: "root" })!),
    );
  });

  it("collapses every local shell into one entry", () => {
    const a = recentFromConfig({ ...serialConfig(""), type: "shell" })!;
    const b = recentFromConfig({ ...serialConfig(""), type: "shell" })!;
    expect(recentIdentity(a)).toBe(recentIdentity(b));
  });
});

describe("withRecent", () => {
  it("promotes a repeat to the front and drops the stale row", () => {
    const first = recentFromConfig(serialConfig("/dev/ttyUSB0", 9600))!;
    const other = recentFromConfig(serialConfig("/dev/ttyUSB1"))!;
    const again = recentFromConfig(serialConfig("/dev/ttyUSB0", 115200))!;

    const list = withRecent(withRecent([first], other), again);
    expect(list.map((r) => r.port)).toEqual(["/dev/ttyUSB0", "/dev/ttyUSB1"]);
    // The *new* settings win, not the old ones.
    expect(list[0].baud_rate).toBe(115200);
  });

  it("never grows past the bound", () => {
    let list: RecentConnection[] = [];
    for (let i = 0; i < MAX_RECENTS * 3; i++) {
      list = withRecent(list, recentFromConfig(serialConfig(`/dev/ttyUSB${i}`))!);
    }
    expect(list).toHaveLength(MAX_RECENTS);
    // Truncation takes from the old end, so the newest entry survives.
    expect(list[0].port).toBe(`/dev/ttyUSB${MAX_RECENTS * 3 - 1}`);
  });
});

describe("framingLabel", () => {
  it("uses the shorthand an embedded engineer reads at a glance", () => {
    expect(framingLabel(recentFromConfig(serialConfig("/dev/x", 115200))!)).toBe("115200 8N1");
    const even = recentFromConfig({ ...serialConfig("/dev/x", 9600), parity: "even", stopBits: 2 })!;
    expect(framingLabel(even)).toBe("9600 8E2");
  });

  it("says nothing for a connection that has no framing", () => {
    expect(framingLabel(recentFromConfig({ ...serialConfig(""), type: "shell" })!)).toBe("");
  });
});
