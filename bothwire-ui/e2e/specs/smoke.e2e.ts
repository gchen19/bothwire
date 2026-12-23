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

describe("Bothwire UI smoke", () => {
  it("renders the main window", async () => {
    await browser.pause(1500);
    await snap("01-launch");

    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 10_000 });
    await snap("02-home");
  });

  it("opens the connection dialog", async () => {
    const newConn = await $('button[title="New Connection"]');
    await newConn.click();
    await browser.pause(500);
    await snap("03-dialog-open");
  });
});
