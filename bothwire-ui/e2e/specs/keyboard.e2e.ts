// Keyboard-only end to end (gh #322).
//
// From launch to a connected serial session that has sent a line, using
// nothing but the keyboard: Tab to move, Enter to activate, arrow keys to pick
// a port, typing into the terminal. There is no `.click()` anywhere in this
// file, and the spec proves it rather than promising it — a capture-phase
// listener counts every pointer and mouse event the webview sees, and the last
// test asserts the count is zero.
//
// The component suites (`src/__tests__/*.a11y.test.tsx`) assert each piece in
// jsdom. This is the one place the pieces are walked together in the real
// WebKitGTK webview, where Tab order, focus return and `<select>` keyboard
// handling are the engine's, not user-event's approximation of them.
//
// Owns pty index 6 — the registry is in scripts/e2e.sh. Ports are exclusive,
// so sharing an index makes the other spec's connect fail outright.

import assert from "node:assert";
import { browser, $ } from "@wdio/globals";

const PORT_INDEX = 6;

/** What has focus, as something a failure message can name. */
async function focused(): Promise<string> {
  return browser.execute(() => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return "body";
    if (el.classList.contains("xterm-helper-textarea")) return "terminal";
    return el.dataset.testid ?? `${el.tagName.toLowerCase()}[${el.getAttribute("aria-label") ?? ""}]`;
  });
}

/**
 * Press Tab until `target` has focus. Fails with the walk it took, so a broken
 * tab order reads as one in the report instead of as a timeout.
 */
async function tabTo(target: string, max = 80): Promise<void> {
  const walk: string[] = [];
  for (let i = 0; i < max; i++) {
    const now = await focused();
    if (now === target) return;
    walk.push(now);
    await browser.keys("Tab");
    await browser.pause(30);
  }
  assert.fail(`Tab never reached ${target} in ${max} presses; walked: ${walk.join(" → ")}`);
}

async function focusIsInsideDialog(): Promise<boolean> {
  return browser.execute(() => {
    const dialog = document.querySelector('[role="dialog"][aria-modal="true"]');
    return !!dialog && dialog.contains(document.activeElement);
  });
}

const suite = process.platform === "win32" ? describe.skip : describe;

suite("Bothwire UI keyboard-only (gh #322)", () => {
  const port = (process.env.BOTHWIRE_E2E_PORTS || "").split(",").filter(Boolean)[PORT_INDEX];

  before(async () => {
    // Wide enough that the sessions pane is expanded and the toolbar keeps its
    // labels — the layout most users have. Resizing the window is not input.
    await browser.setWindowRect(null, null, 1280, 900);
    const home = await $('[data-testid="home-new-connection"]');
    await home.waitForExist({ timeout: 15_000 });
    await browser.pause(800);

    // Count every pointer-shaped event from here on. Capture phase on window,
    // so nothing can stop one before it is counted. Keyboard activation of a
    // button fires a synthetic `click`, so `click` itself is deliberately not
    // counted — `mousedown`/`pointerdown` are what a real pointer produces and
    // a key press never does.
    await browser.execute(() => {
      const w = window as unknown as { __pointerEvents: string[] };
      w.__pointerEvents = [];
      for (const type of [
        "pointerdown",
        "pointerup",
        "mousedown",
        "mouseup",
        "contextmenu",
        "wheel",
      ]) {
        window.addEventListener(type, (e) => w.__pointerEvents.push(e.type), true);
      }
    });
  });

  it("has a pty to connect to", () => {
    assert.ok(
      port,
      `BOTHWIRE_E2E_PORTS has no index ${PORT_INDEX}; run through scripts/e2e.sh, which allocates it`,
    );
  });

  it("opens the connection dialog from the home screen with Tab and Enter", async () => {
    await tabTo("home-new-connection");
    await browser.keys("Enter");
    const dialog = await $('[role="dialog"]');
    await dialog.waitForExist({ timeout: 5_000 });
    await browser.pause(300);
    assert.ok(await focusIsInsideDialog(), `focus did not move into the dialog (on ${await focused()})`);
    assert.strictEqual(await focused(), "tab-serial", "focus should land on the selected connection type");
  });

  it("picks this spec's port with the arrow keys", async () => {
    await tabTo("serial-port-select", 20);
    const select = await $('[data-testid="serial-port-select"]');
    const want: number = await browser.execute(
      (el, value) =>
        Array.from((el as unknown as HTMLSelectElement).options).findIndex((o) => o.value === value),
      select,
      port,
    );
    assert.ok(want >= 0, `${port} is not in the port list`);

    // On WebKitGTK and Chromium an arrow key on a closed <select> changes its
    // value directly, firing `change`, without opening the popup (only macOS
    // opens it). Step until the value is right rather than counting, so an
    // auto-selected first port doesn't throw the arithmetic off.
    for (let i = 0; i < 30 && (await select.getValue()) !== port; i++) {
      const at: number = await browser.execute(
        (el) => (el as unknown as HTMLSelectElement).selectedIndex,
        select,
      );
      await browser.keys(at < want ? "ArrowDown" : "ArrowUp");
      await browser.pause(50);
    }
    assert.strictEqual(await select.getValue(), port, "the arrow keys did not select the port");
    assert.ok(await focusIsInsideDialog(), "focus left the dialog while choosing a port");
  });

  it("connects with Tab and Enter, and the dialog lets go of focus", async () => {
    await tabTo("connect-btn", 40);
    await browser.keys("Enter");
    const hexToggle = await $('[data-testid="hex-view-toggle"]');
    await hexToggle.waitForExist({ timeout: 15_000 });
    await $('[role="dialog"]').waitForExist({ reverse: true, timeout: 5_000 });
    const indicator = await $('[data-testid="connection-indicator"]');
    await indicator.waitForExist({ timeout: 10_000 });
  });

  it("reaches the terminal by Tab and sends a line typed into it", async () => {
    // The sessions pane, then the toolbar, then the terminal — the order the
    // jsdom suite asserts, walked here by the real engine.
    await tabTo("terminal", 80);

    // Through IPC: which decoder is on is not what this checks, and the pane is
    // reached by shortcut elsewhere.
    const enabled = (await browser.executeAsync(
      `var done = arguments[arguments.length - 1];
       var invoke = window.__TAURI_INTERNALS__.invoke;
       invoke("list_sessions")
         .then(function (all) {
           window.__decodedBy = all.filter(function (s) { return s.port === ${JSON.stringify(port)}; })[0].id;
           return invoke("decoder_enable", { id: "at-commands", sessionId: window.__decodedBy });
         })
         .then(function () { done("ok"); }, function (e) { done(String(e)); });`,
    )) as string;
    assert.strictEqual(enabled, "ok");

    const tx = await $('[data-testid="tx-counter"]');
    const before = await tx.getText();
    await browser.keys("AT");
    await browser.keys("Enter");
    await browser.waitUntil(async () => (await tx.getText()) !== before, {
      timeout: 10_000,
      timeoutMsg: `TX counter never moved from "${before}" after typing a line`,
    });

    // The line is decoded as sent, in one message, not one for each key (gh #390).
    const sent = async () =>
      (await browser.executeAsync(
        `var done = arguments[arguments.length - 1];
         window.__TAURI_INTERNALS__.invoke("decoder_messages", { sessionId: window.__decodedBy })
           .then(function (all) {
             done(all.filter(function (m) { return m.direction === "tx"; })
                     .map(function (m) { return m.raw; }));
           }, function (e) { done([String(e)]); });`,
      )) as string[];
    await browser.waitUntil(async () => (await sent()).length > 0, {
      timeout: 5_000,
      timeoutMsg: "the typed line was never decoded",
    });
    assert.deepStrictEqual(await sent(), ["AT"]);
  });

  it("did all of that without a single pointer event", async () => {
    const seen: string[] = await browser.execute(
      () => (window as unknown as { __pointerEvents: string[] }).__pointerEvents,
    );
    assert.deepStrictEqual(seen, [], `pointer/mouse events reached the webview: ${seen.join(", ")}`);
  });
});
