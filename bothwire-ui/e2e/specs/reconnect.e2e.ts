// Unplugging and replugging a device under a live session (gh #302, #360).
//
// The Rust tests cover the backend's half on its own. This is the whole path: a
// device that can really go away, the app noticing, the status bar saying so,
// and the two controls that bring the session back.
//
// Linux only: `serialport` can't open a macOS pty, and Windows has none.
import assert from "node:assert";
import { spawn, ChildProcess } from "node:child_process";
import { createConnection } from "node:net";
import { createInterface } from "node:readline";
import { resolve } from "node:path";
import { browser, $ } from "@wdio/globals";

const suite = process.platform === "linux" ? describe : describe.skip;

// Two names for one device. scripts/e2e.sh puts both in BOTHWIRE_EXTRA_PORTS with
// the same USB identity; a port like that is listed only while it exists.
const DIR = process.env.BOTHWIRE_SOCKET_DIR ?? "";
const FIRST = `${DIR}/dev-a`;
const SECOND = `${DIR}/dev-b`;

let device: ChildProcess | undefined;

async function startDevice() {
  device = spawn("python3", ["-I", resolve(__dirname, "..", "fake-device.py"), FIRST], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  const lines = createInterface({ input: device.stdout! });
  for await (const line of lines) {
    if (line.startsWith("READY ")) return;
  }
  throw new Error("the fake device did not start");
}

/** One request to the device's control socket, e.g. `unplug`. */
function control(request: Record<string, unknown>): Promise<void> {
  return new Promise((done, fail) => {
    const socket = createConnection(`${FIRST}.ctl`);
    socket.on("error", fail);
    socket.once("data", (data) => {
      socket.end();
      const answer = JSON.parse(data.toString());
      if (answer.ok) done();
      else fail(new Error(answer.error));
    });
    socket.write(JSON.stringify(request) + "\n");
  });
}

async function tap(selector: string) {
  const el = await $(selector);
  await el.waitForClickable({ timeout: 15_000 });
  await el.click();
}

async function waitForConnected(connected: boolean) {
  await $(`[data-testid="connection-indicator"][data-connected="${connected}"]`).waitForExist({
    timeout: 15_000,
    timeoutMsg: `the status bar never said connected=${connected}`,
  });
}

const barText = () => $('[data-testid="status-bar"]').getText();
const barColour = async () =>
  (await $('[data-testid="status-bar"]').getCSSProperty("background-color")).parsed.hex;

/** The device's reboot banner arrives in the terminal of the same session. */
async function assertDeviceIsHeard() {
  await control({ cmd: "reset" });
  await browser.waitUntil(async () => !(await barText()).includes("RX: 0"), {
    timeout: 10_000,
    timeoutMsg: "nothing from the device after reconnecting",
  });
}

suite("a device that is unplugged and comes back (gh #302, #360)", () => {
  before(async () => {
    await startDevice();
    await browser.setWindowRect(null, null, 1400, 900);
    await tap('button[title="New Connection"]');
    await tap('[data-testid="tab-serial"]');
    const port = await $('[data-testid="serial-port-select"]');
    await port.waitForExist({ timeout: 10_000 });
    await port.selectByAttribute("value", FIRST);
    await tap('[data-testid="connect-btn"]');
    await waitForConnected(true);
  });

  after(() => {
    device?.kill();
  });

  it("reconnects with one press after a replug, with auto-reconnect off", async () => {
    const toggle = await $('[data-testid="auto-reconnect-toggle"]');
    assert.equal(await toggle.getAttribute("aria-pressed"), "false");
    const connectedColour = await barColour();

    await control({ cmd: "unplug" });
    await waitForConnected(false);
    assert.notEqual(await barColour(), connectedColour, "a dead port looks like a live one");
    assert.match(await $('[data-testid="status-link-times"]').getText(), /^Lost \d\d:\d\d:\d\d$/);

    // Too early: it says why instead of doing nothing.
    await tap('[data-testid="reconnect-btn"]');
    const why = await $('[data-testid="status-bar"] [role="alert"]');
    await why.waitForExist({ timeout: 10_000 });
    // The title, because WebDriver reports no text for an element with
    // `overflow: hidden`, which is what lets a long reason end in an ellipsis.
    assert.match((await why.getAttribute("title")) ?? "", /not attached/);

    await control({ cmd: "replug" });
    await tap('[data-testid="reconnect-btn"]');
    await waitForConnected(true);
    assert.match(
      await $('[data-testid="status-link-times"]').getText(),
      /^Lost \d\d:\d\d:\d\d, back \d\d:\d\d:\d\d$/,
    );
    assert.equal(await barColour(), connectedColour);
    await assertDeviceIsHeard();
  });

  it("follows the device to a new name when auto-reconnect is turned on after the drop", async () => {
    await control({ cmd: "unplug" });
    await waitForConnected(false);
    await control({ cmd: "replug", link: SECOND });

    await tap('[data-testid="auto-reconnect-toggle"]');
    await waitForConnected(true);
    await browser.waitUntil(async () => (await barText()).includes(SECOND), {
      timeout: 5_000,
      timeoutMsg: `the status bar never showed ${SECOND}`,
    });
    await assertDeviceIsHeard();
  });
});
