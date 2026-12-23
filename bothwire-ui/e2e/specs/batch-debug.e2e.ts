/**
 * End-to-end diagnostic for a batch that contains interactive_debug.py.
 * Confirms script-log and breakpoint events flow under script_batch_run
 * (not just script_run).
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
        done({ __error: "no invoke" });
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

async function installEventCollector() {
  return browser.executeAsync((done) => {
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
      done({ __error: "no transformCallback" });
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
  const e2ePort = e2ePorts[0];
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

describe("script_batch_run diagnostic", () => {
  it("surfaces log + breakpoint events while running a batch", async () => {
    await browser.pause(1500);
    await connectFirstSerial();

    const toggle = await $('[data-testid="script-toggle"]');
    await toggle.waitForExist({ timeout: 5_000 });
    await toggle.click();
    await browser.pause(300);

    await installEventCollector();

    const batchId = await invoke<string>("script_batch_run", {
      files: [SCRIPT_PATH],
      stopOnFailure: true,
      delaySec: 0,
    });
    // eslint-disable-next-line no-console
    console.log("batch id:", batchId);

    // Poll for 6 seconds — should see running → log lines → paused.
    for (let s = 0; s < 6; s++) {
      await browser.pause(1000);
      const drained = await drainEvents();
      if (drained.length > 0) {
        // eslint-disable-next-line no-console
        console.log(
          `tick ${s + 1}s — ${drained.length} events:`,
          JSON.stringify(drained, null, 2),
        );
      }
    }

    await snap("batch-01-after-run");

    const bannerText = (await browser.execute(() => {
      const el = document.querySelector(
        '[data-testid="script-breakpoint-banner"]',
      );
      return el ? el.textContent : null;
    })) as string | null;
    // eslint-disable-next-line no-console
    console.log("banner:", bannerText);

    const indicatorState = (await browser.execute(() => {
      const el = document.querySelector(
        '[data-testid="script-state-indicator"]',
      );
      return el ? el.getAttribute("data-state") : null;
    })) as string | null;
    // eslint-disable-next-line no-console
    console.log("indicator:", indicatorState);
  });
});
