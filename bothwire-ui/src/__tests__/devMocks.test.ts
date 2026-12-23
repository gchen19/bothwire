// Guards for the browser dev-mode IPC mock (gh #246).
//
// Two things are worth testing here and they are not the fixture contents:
//
//  1. The mock actually answers `invoke` and delivers events, because the whole
//     point is that the UI boots without a backend. If the transport install
//     silently no-ops, every screen renders empty and looks like an app bug.
//  2. An unhandled command degrades predictably. There are 85 distinct commands
//     in the frontend and this mock deliberately implements a fraction of them,
//     so the fallback is load-bearing, not an edge case.

import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// `src/__tests__/setup.ts` replaces @tauri-apps/api/core and /event globally
// with stubs (`invoke` always resolves `[]`, and `emit` isn't exported at all),
// which is right for component tests but makes this suite meaningless — it
// would assert against the stub instead of the mock transport. A file-level
// vi.mock takes precedence over the setup-level one, so restore the real
// modules here. This applies to devMocks.ts's own imports too, since they
// resolve through the same module graph.
vi.mock("@tauri-apps/api/core", async () => vi.importActual("@tauri-apps/api/core"));
vi.mock("@tauri-apps/api/event", async () => vi.importActual("@tauri-apps/api/event"));

import { invoke } from "@tauri-apps/api/core";
import { listen, emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";
import { installDevMocks, __testing } from "../devMocks";

const { FIXTURES, isListCommand } = __testing;

beforeEach(() => {
  localStorage.clear();
  // Fixture selection reads window.location.search; jsdom defaults to no query,
  // so each test that cares sets it explicitly via localStorage instead.
});

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

describe("installDevMocks", () => {
  it("answers invoke without a Tauri backend", async () => {
    localStorage.setItem("bothwire-dev-fixture", "serial");
    installDevMocks();

    const rows = await invoke("list_sessions");
    expect(rows).toEqual(FIXTURES.serial.sessions);
    expect(FIXTURES.serial.sessions).toHaveLength(1);
  });

  it("serves each fixture's own session list", async () => {
    localStorage.setItem("bothwire-dev-fixture", "empty");
    installDevMocks();
    expect(await invoke("list_sessions")).toEqual([]);

    clearMocks();
    localStorage.setItem("bothwire-dev-fixture", "external");
    installDevMocks();
    // The `DiscoveryResult` shape App reads (gh #324 caught a bare array here).
    const external = await invoke<{ sessions: unknown[]; reaped: string[] }>(
      "discover_external_sessions",
    );
    expect(external.sessions).toHaveLength(1);
    expect(external.reaped).toEqual([]);
  });

  it("delivers events to listen() handlers", async () => {
    localStorage.setItem("bothwire-dev-fixture", "serial");
    installDevMocks();

    const seen: unknown[] = [];
    await listen("serial-rx", (e) => seen.push(e.payload));
    await emit("serial-rx", { sessionId: "mock-serial-1", data: "OK\r\n" });

    expect(seen).toEqual([{ sessionId: "mock-serial-1", data: "OK\r\n" }]);
  });

  it("echoes send_data back as RX so the terminal isn't dead", async () => {
    localStorage.setItem("bothwire-dev-fixture", "serial");
    installDevMocks();

    const seen: string[] = [];
    await listen<{ data: string }>("serial-rx", (e) => seen.push(e.payload.data));
    await invoke("send_data", { sessionId: "mock-serial-1", data: "AT\r" });

    expect(seen).toEqual(["AT\r"]);
  });

  it("replaces the whole settings struct rather than merging (gh #193)", async () => {
    localStorage.setItem("bothwire-dev-fixture", "serial");
    installDevMocks();

    const before = await invoke<{ font_size: number; layout: string }>("get_settings");
    expect(before.font_size).toBe(14);

    // A partial write must not silently keep the old fields — that would hide
    // exactly the clobbering bug the real backend's replace-everything contract
    // exists to make visible.
    await invoke("update_settings", { newSettings: { font_size: 20 } });
    const after = await invoke<{ font_size: number; layout?: string }>("get_settings");
    expect(after.font_size).toBe(20);
    expect(after.layout).toBeUndefined();
  });
});

describe("unhandled commands", () => {
  it("returns [] for list-shaped names and null otherwise", async () => {
    installDevMocks();
    vi.spyOn(console, "warn").mockImplementation(() => {});

    expect(await invoke("json_plugins_list")).toEqual([]);
    expect(await invoke("modbus_frame_log")).toEqual([]);
    expect(await invoke("transfer_start")).toBeNull();
  });

  it("warns once per command, not once per call", async () => {
    installDevMocks();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});

    await invoke("router_status");
    await invoke("router_status");
    await invoke("router_status");

    const forCommand = warn.mock.calls.filter((c) => String(c[0]).includes("router_status"));
    expect(forCommand).toHaveLength(1);
  });
});

describe("isListCommand", () => {
  it("recognises the list-shaped command names in use", () => {
    for (const cmd of [
      "list_ports",
      "list_sessions",
      "macro_list",
      "profile_list",
      "json_plugins_list",
      "protocol_dictionaries_list",
      "modbus_profiles_list",
      "modbus_frame_log",
    ]) {
      expect(isListCommand(cmd), cmd).toBe(true);
    }
  });

  it("leaves scalar commands alone", () => {
    for (const cmd of ["connect", "send_data", "modem_status", "transfer_start"]) {
      expect(isListCommand(cmd), cmd).toBe(false);
    }
  });
});

describe("production safety", () => {
  it("is reachable only from a DEV-guarded dynamic import", () => {
    // The mock must never ship. main.tsx guards the import with
    // `import.meta.env.DEV`, which Vite folds to a literal `false` in a
    // production build so the branch and this module are dropped. Assert the
    // guard is present rather than trusting a comment — a refactor that turns
    // it into a static import would silently bundle fixtures into a release.
    const main = readFileSync(resolve(process.cwd(), "src/main.tsx"), "utf8");
    expect(main).toMatch(/import\.meta\.env\.DEV/);
    expect(main).toMatch(/await import\(["']\.\/devMocks["']\)/);
    // A bare top-level `import ... from "./devMocks"` would defeat the guard.
    expect(main).not.toMatch(/^import .* from ["']\.\/devMocks["']/m);
  });
});
