/**
 * End-to-end diagnostic for interactive_debug.py.
 *
 * Subscribes to the backend Tauri events directly (script-log, script-state)
 * so we see every line the backend emits, regardless of whether the panel
 * would render them. The panel only renders the log pane after a script is
 * loaded via the editor, so relying on DOM state misses early failures.
 */
import { resolve } from "node:path";
import { browser, $ } from "@wdio/globals";

const screenshotsDir = resolve(__dirname, "..", "screenshots");
// Resolve the example script relative to the repo checkout so it works on any
// runner / OS (the spec lives at <repo>/bothwire-ui/e2e/specs/). Overridable via
// BOTHWIRE_E2E_INTERACTIVE_SCRIPT for non-standard layouts.
const SCRIPT_PATH =
  process.env.BOTHWIRE_E2E_INTERACTIVE_SCRIPT ||
  resolve(__dirname, "..", "..", "..", "python", "examples", "interactive_debug.py");

async function snap(name: string) {
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const path = resolve(screenshotsDir, `${stamp}_${name}.png`);
  await browser.saveScreenshot(path);
  // eslint-disable-next-line no-console
  console.log(`saved ${path}`);
  return path;
}

type InvokeResult = { ok?: unknown; __error?: string };

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return (await browser.executeAsync(
    (c, a, done) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__?: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
      };
      const impl = w.__TAURI_INTERNALS__?.invoke;
      if (!impl) {
        done({ __error: "window.__TAURI_INTERNALS__.invoke not found" });
        return;
      }
      impl(c, a).then(
        (v) => done(v),
        (e) => done({ __error: String(e) }),
      );
    },
    cmd,
    args ?? {},
  )) as T;
}

/**
 * Install a global event collector. Emits from Tauri's event bus go into
 * window.__captured so we can read them back with `drain()`.
 */
/**
 * Tauri v2 doesn't expose a global listen on window. Instead, route via the
 * internal IPC: invoke("plugin:event|listen", {event, windowLabel, handler})
 * which returns an event-id, then the event is dispatched to the window
 * through a generated callback on `window[handler]`. We re-use that path by
 * registering a known callback, calling the listen command, and pushing the
 * payloads into a shared array.
 */
async function installEventCollector() {
  await browser.executeAsync((done) => {
    const w = window as unknown as Record<string, unknown> & {
      __TAURI_INTERNALS__?: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        transformCallback?: (cb: (x: unknown) => void) => number;
      };
      __captured?: Array<{ name: string; payload: unknown }>;
    };
    w.__captured = [];
    const internals = w.__TAURI_INTERNALS__;
    if (!internals || !internals.transformCallback) {
      done({ __error: "Tauri internals or transformCallback not found" });
      return;
    }
    const names = [
      "script-log",
      "script-state",
      "batch-progress",
      "batch-finished",
    ];
    const queue: Array<Promise<unknown>> = [];
    for (const n of names) {
      const cbId = internals.transformCallback((ev) => {
        const e = ev as { event: string; payload: unknown };
        (w.__captured as Array<{ name: string; payload: unknown }>).push({
          name: n,
          payload: e.payload,
        });
      });
      queue.push(
        internals.invoke("plugin:event|listen", {
          event: n,
          target: { kind: "Any" },
          handler: cbId,
        }),
      );
    }
    Promise.all(queue).then(
      (r) => done({ ok: true, ids: r }),
      (e) => done({ __error: String(e) }),
    );
  });
}

async function drainEvents(): Promise<
  Array<{ name: string; payload: Record<string, unknown> }>
> {
  return (await browser.execute(() => {
    const w = window as unknown as {
      __captured?: Array<{ name: string; payload: unknown }>;
    };
    const snap = (w.__captured ?? []).slice();
    w.__captured = [];
    return snap;
  })) as Array<{ name: string; payload: Record<string, unknown> }>;
}

async function connectFirstSerial() {
  const newConn = await $('button[title="New Connection"]');
  await newConn.waitForExist({ timeout: 10_000 });
  await newConn.click();
  await browser.pause(300);

  // Select this spec's dedicated virtual serial port (distinct per spec to
  // avoid shared-port state across back-to-back specs; set by scripts/e2e.sh).
  const e2ePorts = (process.env.BOTHWIRE_E2E_PORTS || "").split(",").filter(Boolean);
  const e2ePort = e2ePorts[1];
  if (e2ePort) {
    const portSel = await $('[data-testid="serial-port-select"]');
    await portSel.waitForExist({ timeout: 5_000 });
    await portSel.selectByAttribute("value", e2ePort);
  }

  const connectBtn = await $(
    "//button[contains(., 'Connect') and not(contains(., 'New'))]",
  );
  await connectBtn.waitForExist({ timeout: 5_000 });
  await connectBtn.click();
  await browser.pause(1500);
}

describe("interactive_debug.py diagnostic", () => {
  it("captures every script-* event while running the real script", async () => {
    await browser.pause(1500);
    await connectFirstSerial();
    await snap("diag-01-connected");

    // Open the script panel so the banner/state indicator render in the DOM.
    const toggle = await $('[data-testid="script-toggle"]');
    await toggle.waitForExist({ timeout: 5_000 });
    await toggle.click();
    await browser.pause(300);

    // Install listeners BEFORE firing script_run so we catch early events.
    const installRes = (await installEventCollector()) as InvokeResult;
    // eslint-disable-next-line no-console
    console.log("installEventCollector:", JSON.stringify(installRes));

    // Also list active sessions so we know we have one and it has a
    // script socket.
    const sessions = await invoke<unknown>("list_sessions");
    // eslint-disable-next-line no-console
    console.log("sessions:", JSON.stringify(sessions));

    const status = await invoke<unknown>("session_status", {});
    // eslint-disable-next-line no-console
    console.log("session_status:", JSON.stringify(status));

    // Open the script via the editor so the log pane actually renders in
    // the DOM. Fire script_read_file via invoke and stuff the source into
    // the ScriptPanel by driving the toolbar Open button… except the Open
    // button uses a native file dialog. Instead, call script_read_file
    // from here just to confirm it works, then rely on the banner showing
    // up via events alone — the banner is rendered at the panel top level
    // regardless of scriptPath.
    const sourceRead = await invoke<unknown>("script_read_file", {
      path: SCRIPT_PATH,
    });
    // eslint-disable-next-line no-console
    console.log("script_read_file size:", typeof sourceRead === "string" ? sourceRead.length : "N/A");

    // Toggle the script panel sidebar off so the banner area is nice and
    // visible in the screenshot.
    const runResult = await invoke<unknown>("script_run", {
      path: SCRIPT_PATH,
    });
    // eslint-disable-next-line no-console
    console.log("script_run result:", JSON.stringify(runResult));

    // Poll for 8 seconds, draining events each second so we see ordering.
    for (let s = 0; s < 8; s++) {
      await browser.pause(1000);
      const drained = await drainEvents();
      if (drained.length > 0) {
        // eslint-disable-next-line no-console
        console.log(
          `tick ${s + 1}s — ${drained.length} events:`,
          JSON.stringify(drained, null, 2),
        );
      } else {
        // eslint-disable-next-line no-console
        console.log(`tick ${s + 1}s — no events`);
      }
    }

    await snap("diag-02-after-run");

    // Check the DOM for the actual rendered banner + state indicator.
    const bannerText = (await browser.execute(() => {
      const el = document.querySelector(
        '[data-testid="script-breakpoint-banner"]',
      );
      return el ? el.textContent : null;
    })) as string | null;
    // eslint-disable-next-line no-console
    console.log("DOM breakpoint banner text:", bannerText);

    const indicatorState = (await browser.execute(() => {
      const el = document.querySelector(
        '[data-testid="script-state-indicator"]',
      );
      return el ? el.getAttribute("data-state") : null;
    })) as string | null;
    // eslint-disable-next-line no-console
    console.log("DOM state-indicator:", indicatorState);
  });
});
