import assert from "node:assert";
import { readFileSync } from "node:fs";
import { browser, $ } from "@wdio/globals";

// A setting changed in the UI has to be there after a restart (gh #356). For a
// long time none was: the page sent the save under an argument name the backend
// does not have, and every mocked test agreed with the page. Only the real app
// shows that, so this drives it, reads the file, and starts it again.

const settingsFile = process.env.BOTHWIRE_SETTINGS_FILE!;

function onDisk(): Record<string, unknown> {
  try {
    return JSON.parse(readFileSync(settingsFile, "utf8"));
  } catch {
    return {}; // not written yet
  }
}

async function openSettings() {
  const open = await $('[data-testid="home-settings"]');
  await open.waitForClickable({ timeout: 20_000 });
  await open.click();
  await (await $('[data-testid="settings-dialog"]')).waitForExist({ timeout: 10_000 });
}

const theme = () => browser.execute(() => document.documentElement.dataset.theme);

describe("gh #356 — settings survive a restart", () => {
  it("writes a changed setting to disk and applies it", async () => {
    await openSettings();
    await (await $('[data-testid="settings-theme-mode"]')).selectByAttribute("value", "light");
    await (await $('[data-testid="settings-line-ending"]')).selectByAttribute("value", "raw");

    await browser.waitUntil(() => onDisk().mode === "light" && onDisk().line_ending === "raw", {
      timeout: 10_000,
      timeoutMsg: `the settings were not written to ${settingsFile}`,
    });
    assert.strictEqual(await theme(), "light");
    assert.strictEqual(await (await $('[data-testid="settings-save-error"]')).isExisting(), false);
  });

  it("still has them when the app starts again", async () => {
    await browser.reloadSession();
    // As in wdio.conf.ts `before`: WebView2 starts on about:blank.
    if (process.platform === "win32") await browser.url("http://tauri.localhost/");

    await openSettings();
    assert.strictEqual(await (await $('[data-testid="settings-theme-mode"]')).getValue(), "light");
    assert.strictEqual(await (await $('[data-testid="settings-line-ending"]')).getValue(), "raw");
    assert.strictEqual(await theme(), "light");
  });
});
