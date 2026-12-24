// Dependency audit for CI: production npm packages and Rust crates (gh #401).
//
// Both tools exit 1 for a vulnerability and also when their server can't be
// reached. Only an audit that ran writes a report, so without one, try again. An
// audit that never ran fails: it must not count as a pass.

import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ui = join(dirname(fileURLToPath(import.meta.url)), "..");

const AUDITS = [
  {
    name: "npm audit (production packages)",
    command: ["npm", "audit", "--omit=dev"],
    cwd: ui,
    ran: (report) => "auditReportVersion" in report,
  },
  {
    // Fails on vulnerabilities, not on "unmaintained" warnings, which Tauri's
    // GTK3 bindings raise.
    name: "cargo audit",
    command: ["cargo", "audit"],
    cwd: join(ui, "src-tauri"),
    ran: (report) => "vulnerabilities" in report,
  },
];

function reportOf(stdout) {
  try {
    const report = JSON.parse(stdout);
    return report !== null && typeof report === "object" ? report : {};
  } catch {
    return {};
  }
}

/** "clean", "vulnerable", or "did not run" once `pauses` (in seconds) are used up. */
export function audit({ command, cwd, ran }, { run, sleep, log, pauses = [15, 60] }) {
  for (let attempt = 0; ; attempt++) {
    const result = run([...command, "--json"], cwd);
    if (ran(reportOf(result.stdout))) return result.status === 0 ? "clean" : "vulnerable";
    log(String(result.stderr || result.error || result.stdout).trim());
    if (attempt === pauses.length) return "did not run";
    log(`No report. Trying again in ${pauses[attempt]} s.`);
    sleep(pauses[attempt]);
  }
}

function main() {
  const run = ([program, ...args], cwd) =>
    spawnSync(program, args, { cwd, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  const sleep = (seconds) =>
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, seconds * 1000);

  let failed = false;
  for (const item of AUDITS) {
    console.log(`== ${item.name} ==`);
    const outcome = audit(item, { run, sleep, log: console.log });
    if (outcome === "vulnerable") {
      // Once more for people to read.
      const readable = run(item.command, item.cwd);
      console.log(readable.stdout + readable.stderr);
    }
    console.log(outcome === "did not run" ? "The audit did not run, so this fails." : outcome);
    failed ||= outcome !== "clean";
  }
  process.exit(failed ? 1 : 0);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
