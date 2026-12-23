// Live-hardware Modbus exercise over the two-FTDI RS485 bench.
//
// Topology: Bothwire's Modbus *client* drives the DUT adapter; a pymodbus serial
// server runs on the *server* adapter; A+/A+ and B-/B- are shorted into one
// half-duplex RS485 bus. We drive the ModbusClientPanel through every control
// and capture a screenshot at each step into e2e/modbus-shots/.
//
// This spec is hardware-gated: it only runs when BOTHWIRE_HIL_PORT_DUT and
// BOTHWIRE_HIL_PORT_SERVER are set (the by-id paths of the two FTDI adapters).
// The harness (scripts/e2e.sh) builds + launches the app; we spawn the
// pymodbus server here and select the DUT's /dev/ttyUSBN in the panel.
//
// Seeded server values (see tests/fixtures/pymodbus_serial_server.py):
//   holding @0..  = [100, 200, 300, 400, 500, 0, ...]
//   input   @0..  = [11, 22, 33, 44, 55, 66, 77, 88, 99, 111]
//   coils   @0..  = [T, F, T, F, T, F, ...]
//   discrete@0..  = [F, T, F, T, F, T, ...]
import { spawn, type ChildProcess } from "node:child_process";
import { realpathSync } from "node:fs";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { browser, $ } from "@wdio/globals";

const DUT_BY_ID = process.env.BOTHWIRE_HIL_PORT_DUT ?? "";
const SERVER_BY_ID = process.env.BOTHWIRE_HIL_PORT_SERVER ?? "";
const PY =
  process.env.BOTHWIRE_PYMODBUS_PYTHON ??
  resolve(__dirname, "../../../.venv-pymodbus/bin/python");
const BAUD = 19200;

const shotsDir = resolve(__dirname, "..", "modbus-shots");
mkdirSync(shotsDir, { recursive: true });

let shotN = 0;
async function snap(name: string) {
  shotN += 1;
  const idx = String(shotN).padStart(2, "0");
  const path = resolve(shotsDir, `${idx}-${name}.png`);
  await browser.saveScreenshot(path);
  // eslint-disable-next-line no-console
  console.log(`[modbus-hw] saved ${path}`);
}

// Resolve a /dev/serial/by-id symlink to its current /dev/ttyUSBN node, which
// is what serialport (and thus the panel's port dropdown) reports.
function ttyNode(byId: string): string {
  return realpathSync(byId);
}

// Select an <option> by its value attribute on the React-controlled <select>
// that *contains* that option (so we don't need testids). Dispatches change so
// React's onChange fires.
async function selectByOptionValue(value: string) {
  const sel = await $(`//select[option[@value=${JSON.stringify(value)}]]`);
  await sel.waitForExist({ timeout: 10_000 });
  await sel.selectByAttribute("value", value);
}

// Set a number/text input located by a unique attribute (min/max bounds).
async function setInputByAttr(attr: string, attrVal: string, value: string) {
  const el = await $(`//input[@${attr}=${JSON.stringify(attrVal)}]`);
  await el.waitForExist({ timeout: 10_000 });
  await el.setValue(value);
}

async function clickButtonText(text: string) {
  const btn = await $(`//button[normalize-space()=${JSON.stringify(text)}]`);
  await btn.waitForClickable({ timeout: 10_000 });
  await btn.click();
}

const hwAvailable = Boolean(DUT_BY_ID && SERVER_BY_ID);
const suite = hwAvailable ? describe : describe.skip;

suite("Modbus client over real RS485 (two-FTDI bench)", function () {
  let server: ChildProcess | undefined;
  let dutNode = "";

  before(async function () {
    this.timeout(40_000);
    dutNode = ttyNode(DUT_BY_ID);
    const serverNode = ttyNode(SERVER_BY_ID);

    // Spawn the pymodbus RTU server on the server adapter, wait for READY.
    const fixture = resolve(
      __dirname,
      "..",
      "..",
      "src-tauri",
      "tests",
      "fixtures",
      "pymodbus_serial_server.py",
    );
    server = spawn(
      PY,
      [
        fixture,
        "--port",
        serverNode,
        "--baud",
        String(BAUD),
        "--parity",
        "N",
        "--framer",
        "rtu",
      ],
      { stdio: ["ignore", "pipe", "inherit"] },
    );
    await new Promise<void>((res, rej) => {
      const to = setTimeout(() => rej(new Error("pymodbus server never READY")), 15_000);
      server!.stdout!.on("data", (b: Buffer) => {
        if (b.toString().includes("READY")) {
          clearTimeout(to);
          res();
        }
      });
      server!.on("exit", (code) => rej(new Error(`server exited early (${code})`)));
    });
    // Let the serial server settle on the bus.
    await browser.pause(500);

    // Reach the Modbus panel via the connection dialog's Modbus tab. Its action
    // button opens the dedicated panel (it must NOT create a shell session — see
    // the M1 fix); opening it also reveals the toolbar so the toggle stays
    // reachable from the empty home screen.
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForClickable({ timeout: 15_000 });
    await newConn.click();
    const modbusTab = await $('[data-testid="tab-modbus"]');
    await modbusTab.waitForClickable({ timeout: 10_000 });
    await modbusTab.click();
    const openBtn = await $('[data-testid="connect-btn"]');
    await openBtn.waitForClickable({ timeout: 10_000 });
    await openBtn.click();
    const panel = await $('[data-testid="modbus-panel"]');
    await panel.waitForExist({ timeout: 10_000 });
    await browser.pause(400);
  });

  after(async function () {
    server?.kill("SIGTERM");
    await browser.pause(300);
  });

  it("shows the connection form", async () => {
    await snap("connection-form");
  });

  it("connects to the DUT adapter over RTU", async () => {
    // transport already serialRtu by default; choose port + baud + parity.
    await selectByOptionValue(dutNode); // port dropdown
    await selectByOptionValue(String(BAUD)); // baud dropdown
    await selectByOptionValue("none"); // parity dropdown
    await setInputByAttr("max", "247", "1"); // unit id
    await snap("connection-filled");
    await clickButtonText("Connect");
    // Wait for the active-session request form to render.
    const reqTitle = await $('//div[contains(@class,"modbus-section-title") and contains(.,"Request")]');
    await reqTitle.waitForExist({ timeout: 15_000 });
    await browser.pause(500);
    await snap("connected");
  });

  it("reads holding registers (FC03) and shows the table", async () => {
    await selectByOptionValue("3"); // FC03
    await setInputByAttr("max", "65535", "0"); // address
    await setInputByAttr("max", "125", "10"); // quantity
    await browser.pause(200);
    await clickButtonText("Read");
    const table = await $(".modbus-table");
    await table.waitForExist({ timeout: 10_000 });
    await browser.pause(400);
    await snap("fc03-holding-registers");
  });

  it("interprets registers as Float32 and UInt32", async () => {
    await selectByOptionValue("float32");
    await browser.pause(300);
    await snap("interpret-float32");
    await selectByOptionValue("uint32");
    await browser.pause(300);
    await snap("interpret-uint32");
    await selectByOptionValue("uint16"); // back to default
  });

  it("toggles traditional 4xxxx address notation", async () => {
    await selectByOptionValue("traditional");
    await browser.pause(300);
    await snap("address-base-traditional");
    await selectByOptionValue("zero");
  });

  it("reads input registers (FC04)", async () => {
    await selectByOptionValue("4");
    await browser.pause(200);
    await clickButtonText("Read");
    await browser.pause(500);
    await snap("fc04-input-registers");
  });

  it("reads coils (FC01) and shows the coil list", async () => {
    await selectByOptionValue("1");
    await browser.pause(200);
    await clickButtonText("Read");
    await browser.pause(500);
    await snap("fc01-coils");
  });

  it("writes a single register (FC06) then reads it back", async () => {
    await selectByOptionValue("6"); // FC06 write single register
    await browser.pause(200);
    await setInputByAttr("max", "65535", "5"); // address 5
    // value input is text with placeholder; set via the Value text input.
    const valInput = await $('input[placeholder="e.g. 42 or 0x002A"]');
    await valInput.setValue("0x1234");
    await snap("fc06-write-form");
    await clickButtonText("Write");
    await browser.pause(500);
    // read it back
    await selectByOptionValue("3");
    await browser.pause(200);
    await setInputByAttr("max", "65535", "5");
    await setInputByAttr("max", "125", "1");
    await clickButtonText("Read");
    await browser.pause(500);
    await snap("fc06-readback");
  });

  it("polls and populates the frame log", async () => {
    await selectByOptionValue("3");
    await setInputByAttr("max", "65535", "0");
    await setInputByAttr("max", "125", "8");
    await clickButtonText("Start Poll");
    await browser.pause(2500); // let several poll cycles + frames accumulate
    await snap("polling-active");
    await clickButtonText("Stop");
    await browser.pause(500);
    await snap("frame-log");
  });

  it("shows the annotated frame-field breakdown when toggled", async () => {
    const fieldToggle = await $('button[title="Toggle field details"]');
    await fieldToggle.waitForClickable({ timeout: 10_000 });
    await fieldToggle.click();
    await browser.pause(400);
    // Bring the frame log into view (it sits below the register table).
    const log = await $(".modbus-frame-log");
    await log.scrollIntoView({ block: "center" });
    await browser.pause(400);
    await snap("frame-log-fields");
  });

  it("shows the server / simulator mode UI", async () => {
    const serverTab = await $('//button[@role="tab" and normalize-space()="Server / Simulator"]');
    await serverTab.click();
    await browser.pause(500);
    await snap("server-mode-form");
  });
});
