// GUI + CLI/MCP coexistence (#93).
//
// The GUI app launched by the harness starts the AppControlServer on
// /tmp/bothwire-app.sock (lib.rs setup). This spec proves that, *while the GUI is
// running*, the two external control surfaces can reach it:
//   1. the `bothwire` CLI  — `sessions list --json` → AppControlServer list_sessions
//   2. the `bothwire-mcp` server — MCP `health` tool → AppControlServer app_status
//
// Without this, a broken socket binding would silently disable all CLI/MCP
// control while the GUI itself still looks fine.
import { resolve } from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import assert from "node:assert";
import { browser, $ } from "@wdio/globals";
import { cargoTargetDir } from "../cargoTarget";

const tauriRoot = resolve(__dirname, "..", "..", "src-tauri");
// Resolve from the SAME target dir cargo actually wrote to (a runner may redirect
// it via CARGO_TARGET_DIR), matching wdio.conf's app-binary resolution — a
// hardcoded `target/debug` misses the bins when the box redirects the target dir.
const binDir = resolve(cargoTargetDir(tauriRoot), "debug");
const binPath = (name: string) =>
  resolve(binDir, process.platform === "win32" ? `${name}.exe` : name);

// Minimal MCP stdio client: spawn the server, do the initialize handshake, call
// one tool, return its result. rmcp's stdio transport is newline-delimited
// JSON-RPC 2.0, so we frame messages by '\n'.
function mcpCallTool(
  serverBin: string,
  toolName: string,
  timeoutMs = 20_000,
): Promise<any> {
  return new Promise((resolvePromise, reject) => {
    const child = spawn(serverBin, [], {
      stdio: ["pipe", "pipe", "pipe"],
      env: { ...process.env, BOTHWIRE_MCP_TOOLS: "full" },
    });
    let stdout = "";
    let settled = false;
    const timer = setTimeout(() => finish(new Error(`MCP call timed out:\n${stdout}`)), timeoutMs);

    function finish(err: Error | null, value?: any) {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      try { child.kill(); } catch { /* already gone */ }
      if (err) reject(err);
      else resolvePromise(value);
    }

    child.on("error", finish);
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      stdout += chunk;
      for (const line of stdout.split("\n").slice(0, -1)) {
        if (!line.trim()) continue;
        let msg: any;
        try { msg = JSON.parse(line); } catch { continue; }
        if (msg.id === 2) {
          if (msg.error) return finish(new Error(`tools/call error: ${JSON.stringify(msg.error)}`));
          finish(null, msg.result);
        }
      }
      // keep only the trailing partial line
      const lastNl = stdout.lastIndexOf("\n");
      if (lastNl >= 0) stdout = stdout.slice(lastNl + 1);
    });

    const send = (obj: object) => child.stdin.write(JSON.stringify(obj) + "\n");
    send({
      jsonrpc: "2.0", id: 1, method: "initialize",
      params: {
        protocolVersion: "2024-11-05",
        capabilities: {},
        clientInfo: { name: "coexistence-test", version: "1.0.0" },
      },
    });
    send({ jsonrpc: "2.0", method: "notifications/initialized" });
    send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: toolName, arguments: {} } });
  });
}

describe("GUI + CLI/MCP coexistence", () => {
  before(async () => {
    // Make sure the GUI has fully started (so the AppControlServer is bound).
    const newConn = await $('button[title="New Connection"]');
    await newConn.waitForExist({ timeout: 15_000 });
    await browser.pause(500);
    for (const name of ["bothwire", "bothwire-mcp"]) {
      assert.ok(
        existsSync(binPath(name)),
        `${name} binary not found at ${binPath(name)} — cargo build should co-build it with bothwire-ui`,
      );
    }
  });

  it("bothwire CLI reaches the running app's control socket", () => {
    const out = execFileSync(binPath("bothwire"), ["sessions", "list", "--json"], {
      encoding: "utf8",
      timeout: 15_000,
    });
    const parsed = JSON.parse(out);
    // The app-socket path returns {ok:true, sessions:[...]}. The headless
    // discovery fallback returns a bare array — which would mean the CLI did
    // NOT reach the AppControlServer, so require the ok-shaped response.
    assert.strictEqual(parsed.ok, true, `expected app-socket response, got: ${out}`);
    assert.ok(Array.isArray(parsed.sessions), `expected sessions array, got: ${out}`);
  });

  it("bothwire-mcp reaches the running app via the health tool", async () => {
    const result = await mcpCallTool(binPath("bothwire-mcp"), "health");
    // MCP tool result: { content: [{ type: "text", text: "<json>" }], ... }
    const text = result?.content?.[0]?.text;
    assert.ok(text, `no text content in MCP result: ${JSON.stringify(result)}`);
    const health = JSON.parse(text);
    assert.strictEqual(health.ok, true, `health not ok: ${text}`);
    assert.strictEqual(health.app?.running, true, `app not reported running: ${text}`);
  });
});
