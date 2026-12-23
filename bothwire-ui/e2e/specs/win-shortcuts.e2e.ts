// Verification of gh #233 on a REAL Windows host (gh #269) (WebView2), which nothing else
// covers: the unit tests pin the platform with `__setPlatformForTests`, and
// jsdom reports neither a Windows `navigator.platform` nor real key events. So
// the two things that actually decide whether the fix works in the shipped app —
// what the webview reports about its platform, and whether a Ctrl chord reaches
// the handler — have never been observed on Windows.
//
// Before #233 every non-macro default was `Cmd+…`, i.e. `metaKey` = the Windows
// key, which the shell claims before the app sees it. 14 of 23 defaults were
// dead here.

import assert from "node:assert";
import { browser, $ } from "@wdio/globals";

/** True while the New Connection dialog is on screen. */
async function dialogOpen(): Promise<boolean> {
  return $('[data-testid="tab-serial"]').then((el) => el.isExisting());
}

/**
 * Close the dialog via its Cancel button and *prove* it closed.
 *
 * The first version of this spec pressed Escape and assumed. It doesn't close
 * the dialog, so the negative-control test below inherited an already-open
 * dialog and "failed" without the app doing anything wrong. visual.e2e.ts
 * closes with Cancel for the same reason.
 */
async function closeDialog() {
  if (!(await dialogOpen())) return;
  const cancel = await $("button=Cancel");
  await cancel.waitForClickable({ timeout: 10_000 });
  await cancel.click();
  await browser.waitUntil(async () => !(await dialogOpen()), {
    timeout: 10_000,
    timeoutMsg: "the connection dialog would not close",
  });
}

const suite = process.platform === "win32" ? describe : describe.skip;

suite("gh #233 — platform-resolved shortcuts on real Windows", () => {
  before(async () => {
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 20_000 });
    await browser.pause(1000);
  });

  it("the webview reports a Windows platform to platform.ts", async () => {
    // platform.ts reads these three, in this order. If none says "win" the
    // whole resolution falls back to "linux" and, while Ctrl would still be
    // chosen, it would be by accident rather than by detection.
    const nav = await browser.execute(() => ({
      uaDataPlatform:
        (navigator as unknown as { userAgentData?: { platform?: string } })
          .userAgentData?.platform ?? null,
      platform: navigator.platform ?? null,
      userAgent: navigator.userAgent ?? null,
    }));
    console.log("[#233] navigator =", JSON.stringify(nav));

    const first = (nav.uaDataPlatform || nav.platform || nav.userAgent || "").toLowerCase();
    assert.ok(
      first.includes("win"),
      `platform.ts would not detect Windows from: ${JSON.stringify(nav)}`,
    );
    assert.ok(
      !first.includes("mac"),
      `"mac" wins over "win" in platform.ts's if-chain: ${JSON.stringify(nav)}`,
    );
  });

  it("Ctrl+Shift+N opens the connection dialog", async () => {
    // The headline regression: this default shipped as Cmd+Shift+N and could
    // never fire on Windows.
    await closeDialog(); // start from a known state, not an assumed one
    await browser.keys(["Control", "Shift", "n"]);
    await browser.pause(800);
    assert.ok(await dialogOpen(), "Ctrl+Shift+N did not open the connection dialog");
    await closeDialog();
  });

  it("the Windows key does NOT stand in for Ctrl", async () => {
    // useKeyboardShortcuts resolves the stored *binding*, deliberately not the
    // pressed combo, so a Meta chord must not satisfy a Ctrl binding. (In real
    // use the shell eats this before the app sees it; WebDriver delivers it
    // synthetically, which is exactly what makes it testable.)
    await closeDialog();
    assert.ok(!(await dialogOpen()), "precondition: dialog must be closed first");

    await browser.keys(["Meta", "Shift", "n"]);
    await browser.pause(800);
    assert.ok(
      !(await dialogOpen()),
      "Meta+Shift+N opened the dialog — a Super press is standing in for Ctrl",
    );
  });

  it("Ctrl+, opens Settings and the bindings read Ctrl, not Cmd", async () => {
    await closeDialog();
    await browser.keys(["Control", ","]);
    await browser.pause(1000);

    const row = await $('[data-testid="keybinding-row-toggle_hex"]');
    assert.ok(await row.isExisting(), "Ctrl+, did not open Settings");

    const text = await row.getText();
    console.log("[#233] toggle_hex row =", JSON.stringify(text));
    assert.ok(
      text.includes("Ctrl"),
      `Toggle Hex View should be bound to a Ctrl chord here, got: ${text}`,
    );
    assert.ok(
      !text.includes("Cmd"),
      `a Cmd binding is unreachable on Windows, got: ${text}`,
    );
  });
});
