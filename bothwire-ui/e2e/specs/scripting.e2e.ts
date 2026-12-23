import { resolve } from "node:path";
import { browser, $ } from "@wdio/globals";

const screenshotsDir = resolve(__dirname, "..", "screenshots");

async function snap(name: string) {
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const path = resolve(screenshotsDir, `${stamp}_${name}.png`);
  await browser.saveScreenshot(path);
  // eslint-disable-next-line no-console
  console.log(`saved ${path}`);
  return path;
}

// Connect to the first available serial port at 9600 baud, read-only behavior
// (we don't send anything). If no port is available or the connect fails, the
// spec snaps the error state and bails — the Script toggle requires a serial
// session, so without one the panel can't be exercised end-to-end.
async function connectFirstSerial(): Promise<boolean> {
  const newConn = await $('button[title="New Connection"]');
  await newConn.waitForExist({ timeout: 10_000 });
  await newConn.click();
  await browser.pause(300);

  // Select this spec's dedicated virtual serial port (distinct per spec to
  // avoid shared-port state across back-to-back specs; set by scripts/e2e.sh).
  const e2ePorts = (process.env.BOTHWIRE_E2E_PORTS || "").split(",").filter(Boolean);
  const e2ePort = e2ePorts[2];
  if (e2ePort) {
    const portSel = await $('[data-testid="serial-port-select"]');
    await portSel.waitForExist({ timeout: 5_000 });
    await portSel.selectByAttribute("value", e2ePort);
  }

  // The Serial tab is the default tab in the ConnectionDialog; defaults are
  // fine — Bothwire just opens the tty, doesn't transmit anything.
  // button=Connect does an exact text match, which fails if the button
  // contains an icon node. Use an XPath contains() to be resilient.
  const connectBtn = await $(
    "//button[contains(., 'Connect') and not(contains(., 'New'))]",
  );
  await connectBtn.waitForExist({ timeout: 5_000 });
  try {
    await connectBtn.click();
  } catch {
    return false;
  }
  await browser.pause(1500);

  // If a session toolbar appeared, we connected.
  const toggle = await $('[data-testid="script-toggle"]');
  return await toggle.isExisting();
}

describe("ScriptPanel smoke", () => {
  it("renders the rewritten toolbar + placeholder once a serial session is open", async () => {
    await browser.pause(1500);

    const connected = await connectFirstSerial();
    if (!connected) {
      await snap("scripting-00-no-serial-skipping");
      return;
    }

    const toggle = await $('[data-testid="script-toggle"]');
    await toggle.click();
    await browser.pause(300);

    const panel = await $('[data-testid="script-panel"]');
    await panel.waitForExist({ timeout: 5_000 });
    await snap("scripting-01-panel-open");

    for (const id of [
      "script-toolbar",
      "script-open-btn",
      "script-run-btn",
      "script-stop-btn",
      "script-state-indicator",
      "script-overflow",
      "script-open-placeholder-btn",
    ]) {
      const el = await $(`[data-testid="${id}"]`);
      if (!(await el.isExisting())) {
        throw new Error(`expected [data-testid="${id}"] to be in DOM`);
      }
    }

    // Log housekeeping moved into the header's `⋯` menu (gh #239) — the header
    // carried eleven icon-only buttons, several reading as duplicates of the
    // batch list's. Assert it is a move, not a removal.
    await (await $('[data-testid="script-overflow"]')).click();
    for (const id of [
      "script-save-log-btn",
      "script-copy-log-btn",
      "script-clear-log-btn",
      "script-autoscroll-toggle",
    ]) {
      const el = await $(`[data-testid="${id}"]`);
      await el.waitForExist({ timeout: 5_000 });
      if (!(await el.isExisting())) {
        throw new Error(`expected [data-testid="${id}"] inside the script overflow menu`);
      }
    }
    await browser.keys("Escape");

    const state = await (
      await $('[data-testid="script-state-indicator"]')
    ).getAttribute("data-state");
    if (state !== "idle") {
      throw new Error(`expected data-state=idle on first render, got ${state}`);
    }

    const runBtn = await $('[data-testid="script-run-btn"]');
    const stopBtn = await $('[data-testid="script-stop-btn"]');
    if (await runBtn.isEnabled()) {
      throw new Error("Run should be disabled before opening a script");
    }
    if (await stopBtn.isEnabled()) {
      throw new Error("Stop should be disabled before a run is active");
    }
  });
});
