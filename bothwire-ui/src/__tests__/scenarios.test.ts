// The scenario format has two parsers — `parseScenario` here and
// `parse_scenario` in e2e/virtual-serial.py — because one drives the browser
// and the other drives a pty. Five directives is small enough that duplicating
// them is cheaper than a bridge, but only if both are pinned (gh #281).
//
// These tests also assert the *content* of the committed scenarios: a scenario
// whose NMEA checksums or Modbus CRCs are wrong is worse than no scenario, because
// it teaches a decoder's error path while looking like the happy path.

import { describe, it, expect, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async () => vi.importActual("@tauri-apps/api/core"));
vi.mock("@tauri-apps/api/event", async () => vi.importActual("@tauri-apps/api/event"));

import { parseScenario, __testing } from "../devMocks";

const { SCENARIOS: RAW_SCENARIOS } = __testing as { SCENARIOS: Record<string, string> };

// Git may hand a Windows checkout CRLF even though `.gitattributes` pins `*.scn`
// to LF — a clone made before that pin, or `core.autocrlf` set by hand, still
// carries \r. `parseScenario` strips it; these content assertions anchor on `$`
// and would not, so they read a normalised copy rather than each growing a
// `\r?`. What is under test here is checksums and directives, not line endings.
const SCENARIOS: Record<string, string> = Object.fromEntries(
  Object.entries(RAW_SCENARIOS).map(([k, v]) => [k, v.replace(/\r\n/g, "\n")]),
);

describe("parseScenario", () => {
  it("reads every directive and ignores comments and rate", () => {
    const { steps, repeatAt } = parseScenario(
      ["# a comment", "@rate 4800", "@repeat", ">HELLO", "@delay 250", "@hex 01 0D 0A FF"].join("\n"),
    );
    expect(repeatAt).toBe(0);
    expect(steps).toEqual([
      { kind: "bytes", data: "HELLO\r\n" },
      { kind: "delay", ms: 250 },
      { kind: "bytes", data: "\x01\r\n\xff" },
    ]);
  });

  it("maps hex bytes one-to-one, including those that look like line endings", () => {
    // 0x0D and 0x0A inside a binary frame must survive as single code units.
    // Mangling them is the exact failure the pty's raw mode also guards against.
    const { steps } = parseScenario("@hex 0D 0A 1B 7F 80 FF");
    const data = (steps[0] as { data: string }).data;
    expect([...data].map((c) => c.charCodeAt(0))).toEqual([0x0d, 0x0a, 0x1b, 0x7f, 0x80, 0xff]);
  });

  it("treats a file with no @repeat as play-once", () => {
    expect(parseScenario(">ONE\n>TWO").repeatAt).toBeNull();
  });
});

describe("committed scenarios", () => {
  it("ship the four the docs advertise, all non-empty", () => {
    for (const name of ["nmea", "at", "modbus-rtu", "chatty"]) {
      expect(SCENARIOS[name], name).toBeTruthy();
      expect(parseScenario(SCENARIOS[name]).steps.length, name).toBeGreaterThan(4);
    }
  });

  it("NMEA sentences carry correct XOR checksums, except the deliberate one", () => {
    const lines = SCENARIOS.nmea.split("\n").filter((l) => l.startsWith(">$"));
    let valid = 0;
    let invalid = 0;
    for (const line of lines) {
      const m = /^>\$(.+)\*([0-9A-F]{2})$/.exec(line);
      expect(m, `unparseable sentence: ${line}`).not.toBeNull();
      const body = m![1];
      let sum = 0;
      for (const ch of body) sum ^= ch.charCodeAt(0);
      if (sum === parseInt(m![2], 16)) valid++;
      else invalid++;
    }
    expect(valid).toBeGreaterThan(20);
    // Exactly one bad sentence, on purpose — the decoder's invalid path is worth
    // seeing rendered, and an accidental second one would be indistinguishable.
    expect(invalid).toBe(1);
  });

  it("Modbus RTU frames carry correct CRC16", () => {
    const crc16 = (bytes: number[]) => {
      let crc = 0xffff;
      for (const b of bytes) {
        crc ^= b;
        for (let i = 0; i < 8; i++) crc = crc & 1 ? (crc >> 1) ^ 0xa001 : crc >> 1;
      }
      return [crc & 0xff, (crc >> 8) & 0xff];
    };
    const frames = SCENARIOS["modbus-rtu"]
      .split("\n")
      .filter((l) => l.startsWith("@hex "))
      .map((l) => l.slice(5).trim().split(/\s+/).map((h) => parseInt(h, 16)));
    expect(frames.length).toBeGreaterThan(4);
    for (const frame of frames) {
      const body = frame.slice(0, -2);
      expect(crc16(body), `bad CRC on ${frame.map((b) => b.toString(16)).join(" ")}`)
        .toEqual(frame.slice(-2));
    }
  });

  it("AT scenario contains a URC, an OK and an ERROR", () => {
    // The three classifications the AT decoder distinguishes. A scenario that
    // only ever says OK exercises one third of it.
    expect(SCENARIOS.at).toMatch(/^>\+CREG:/m);
    expect(SCENARIOS.at).toMatch(/^>OK$/m);
    expect(SCENARIOS.at).toMatch(/^>ERROR$/m);
  });
});
