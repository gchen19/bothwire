// What the installers call themselves (gh #366). Once somebody has installed a
// release, changing any of these makes the next one a different product to the
// operating system: two copies on Windows, a second set of permissions on
// macOS. If a test here fails, that is the question to answer before editing it.

import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { SIDEBAR_AUTO_RAIL_BREAKPOINT } from "../components/Sidebar";

const UI = resolve(__dirname, "../..");
const conf = JSON.parse(readFileSync(resolve(UI, "src-tauri/tauri.conf.json"), "utf8"));

describe("package identity", () => {
  it("has a fixed identifier, publisher and MSI upgrade code", () => {
    // Already the project's next name (gh #368), so that rename leaves it alone.
    expect(conf.identifier).toBe("io.github.gchen19.bothwire");
    // Names the Windows registry key both installers keep their state under.
    expect(conf.bundle.publisher).toBe("George Chen");
    // Unset, Tauri derives it from productName, so a rename would change it.
    expect(conf.bundle.windows.wix.upgradeCode).toBe("0a82a0cf-e558-5cb0-8dd8-dc9bf651520f");
  });

  it("is the identifier the Windows E2E harness resets", () => {
    const harness = readFileSync(resolve(UI, "scripts/e2e.ps1"), "utf8");
    expect(harness).toContain(`$appId = "${conf.identifier}"`);
  });

  it("compiles the frontend for the oldest macOS it claims", () => {
    // macOS 12.3 shipped Safari 15.4.
    expect(conf.bundle.macOS.minimumSystemVersion).toBe("12.3");
    expect(readFileSync(resolve(UI, "vite.config.ts"), "utf8")).toContain('target: "safari15.4"');
  });

  it("opens wide enough to show the sessions pane expanded", () => {
    const [win] = conf.app.windows;
    expect(win.width).toBeGreaterThan(SIDEBAR_AUTO_RAIL_BREAKPOINT);
    expect(win.minWidth).toBeLessThanOrEqual(win.width);
    expect(win.minHeight).toBeLessThanOrEqual(win.height);
  });
});
