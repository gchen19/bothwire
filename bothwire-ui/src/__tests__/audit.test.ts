import { describe, expect, it, vi } from "vitest";
// @ts-expect-error -- plain JavaScript, no declarations
import { audit } from "../../scripts/audit.mjs";

const npm = { command: ["npm", "audit"], cwd: ".", ran: (r: object) => "auditReportVersion" in r };
const clean = { status: 0, stdout: '{"auditReportVersion":2}', stderr: "" };
const vulnerable = { status: 1, stdout: '{"auditReportVersion":2}', stderr: "" };
const down = { status: 1, stdout: '{"message":"connect ECONNREFUSED"}', stderr: "npm error" };

function outcome(...results: object[]) {
  const run = vi.fn();
  results.forEach((r) => run.mockReturnValueOnce(r));
  const sleep = vi.fn();
  const result = audit(npm, { run, sleep, log: () => {}, pauses: [1, 2] });
  return { result, runs: run.mock.calls.length, pauses: sleep.mock.calls.flat() };
}

describe("dependency audit (gh #401)", () => {
  it("passes a clean report", () => {
    expect(outcome(clean)).toEqual({ result: "clean", runs: 1, pauses: [] });
  });

  it("fails on a vulnerability without trying again", () => {
    expect(outcome(vulnerable)).toEqual({ result: "vulnerable", runs: 1, pauses: [] });
  });

  it("tries again when the server can't be reached", () => {
    expect(outcome(down, clean)).toEqual({ result: "clean", runs: 2, pauses: [1] });
    expect(outcome(down, down, vulnerable).result).toBe("vulnerable");
  });

  it("fails when the audit never ran", () => {
    expect(outcome(down, down, down)).toEqual({ result: "did not run", runs: 3, pauses: [1, 2] });
  });

  it.each([
    ["no output", { status: 0, stdout: "", stderr: "" }],
    ["output that isn't JSON", { status: 0, stdout: "ok", stderr: "" }],
    ["null", { status: 0, stdout: "null", stderr: "" }],
    ["a missing program", { status: null, stdout: null, stderr: null, error: new Error("ENOENT") }],
  ])("does not take %s for a pass", (_, result) => {
    expect(outcome(result, result, result).result).toBe("did not run");
  });
});
