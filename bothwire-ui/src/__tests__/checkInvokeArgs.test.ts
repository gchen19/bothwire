// The gh #356 guard, tested against small fixture trees. The bug it exists for
// is the first rejection: a check that quietly found nothing would pass on the
// real tree just as well as a working one.

import { describe, it, expect, afterEach } from "vitest";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const SCRIPT = resolve(__dirname, "../../scripts/check-invoke-args.mjs");

const dirs: string[] = [];
afterEach(() => {
  while (dirs.length) rmSync(dirs.pop()!, { recursive: true, force: true });
});

const RUST = `
#[cfg(test)]
mod test_rng;

#[tauri::command]
fn update_settings<R: Runtime>(
    new_settings: AppSettings, // a comment, with (brackets
    origin: Option<String>,
    state: State<'_, AppState>,
    app: AppHandle<R>,
) -> Result<(), String> {}

#[tauri::command(rename_all = "snake_case")]
#[allow(clippy::too_many_arguments)]
pub async fn snake(map: HashMap<String, u8>, two_words: u8, on_event: tauri::ipc::Channel<u8>) {}

#[tauri::command]
fn dump_a(since_index: Option<usize>) {}
#[tauri::command]
fn dump_b(since_index: Option<usize>) {}

#[tauri::command]
fn forgotten() {}

// #[tauri::command]
// fn removed() {}

fn run() {
    tauri::generate_handler![update_settings, a::snake, dump_a, /* , */ dump_b];
}

#[cfg(test)]
mod tests {
    fn t() { tauri::generate_handler![forgotten]; }
}
`;

/** Run the check over `files` (paths under src/) and the Rust above. */
function check(files: Record<string, string>, rust = RUST): { code: number | null; out: string } {
  const dir = mkdtempSync(join(tmpdir(), "bothwire-invoke-"));
  dirs.push(dir);
  const all = { "src-tauri/src/lib.rs": rust, ...files };
  for (const [path, text] of Object.entries(all)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  }
  const r = spawnSync(process.execPath, [SCRIPT, dir], { encoding: "utf8" });
  return { code: r.status, out: r.stdout + r.stderr };
}

const app = (body: string) => ({
  "src/app.ts": `import { invoke } from "@tauri-apps/api/core";\ndeclare const router: boolean;\n${body}\n`,
});

const GOOD = `invoke("update_settings", { newSettings: {} });`;

describe("check-invoke-args", () => {
  it("accepts calls that match, however they are written", () => {
    const { code, out } = check({
      ...app(`
        ${GOOD}
        const origin = "me";
        invoke<void>("update_settings", { newSettings: {}, origin });
        const base = { map: {} };
        invoke("snake", { ...base, two_words: 1, on_event: null });
        const cmd = router ? "dump_a" : "dump_b";
        invoke(cmd, { sinceIndex: 1 });
        invoke(cmd);
        invoke("plugin:event|emit", { anything: 1 });
      `),
      "src/other.ts": `const invoke = (a: string, b: object) => [a, b]; invoke("not tauri", {});`,
    });
    expect(out).toMatch(/6 calls match 5 Rust commands/);
    expect(code).toBe(0);
  });

  it.each([
    ["the wrong name, as in gh #356", `invoke("update_settings", { settings: {} });`, [
      "unknown argument settings",
      "missing argument newSettings",
      "update_settings(newSettings, origin?)",
    ]],
    ["no arguments", `invoke("update_settings");`, ["missing argument newSettings"]],
    ["a value that may be left out", `declare const a: { newSettings?: object }; invoke("update_settings", a);`, [
      "missing argument newSettings",
    ]],
    ["a Channel, which the page does send", `invoke("snake", { map: {}, two_words: 1 });`, [
      "missing argument on_event",
    ]],
    ["a wrong name behind a const command", `const c = router ? "dump_a" : "dump_b"; invoke(c, { since: 1 });`, [
      "unknown argument since — the command is dump_a(",
      "unknown argument since — the command is dump_b(",
    ]],
    ["a wrong name in one branch", `invoke("dump_a", router ? { sinceIndex: 1 } : { index: 1 });`, [
      "unknown argument index",
    ]],
    ["a command that does not exist", `invoke("removed");`, ["removed: no such command"]],
    ["a command nobody registered", `invoke("forgotten");`, ["forgotten is not in generate_handler![]"]],
    ["a command it cannot resolve", `declare const c: string; invoke(c);`, ["cannot tell which command"]],
    ["arguments it cannot resolve", `declare const a: Record<string, unknown>; invoke("dump_a", a);`, [
      "cannot tell which arguments",
    ]],
    ["an import under another name", `import { invoke as call } from "@tauri-apps/api/core"; call("removed");`, [
      "removed: no such command",
    ]],
  ])("rejects %s", (_name, body, messages) => {
    const { code, out } = check(app(body));
    expect(code).toBe(1);
    for (const m of messages) expect(out).toContain(m);
    expect(out).toMatch(/src\/app\.ts:\d+ /);
  });

  it("rejects tests and browser mocks that use a wrong name", () => {
    const { code, out } = check({
      ...app(GOOD),
      "src/__tests__/a.test.ts": `
        expect(invoke).toHaveBeenCalledWith("update_settings", { settings: 1 });
        expect(invoke).toHaveBeenNthCalledWith(1, "update_settings", expect.objectContaining({ theirs: 1 }));
        expect(invoke).toHaveBeenCalledWith("update_settings", expect.anything());
        expect(invoke).toHaveBeenCalledWith("snake", { map: {} });
      `,
      "src/devMocks.ts": `export const HANDLERS = { update_settings: (args: any) => args.mocked };`,
    });
    expect(code).toBe(1);
    expect(out).toContain("src/__tests__/a.test.ts:2 unknown argument settings");
    expect(out).toContain("src/__tests__/a.test.ts:3 unknown argument theirs");
    expect(out).toContain("src/devMocks.ts:1 unknown argument mocked");
    expect(out.match(/unknown|missing/g)).toHaveLength(3);
  });

  it("fails rather than passing when it finds nothing to compare", () => {
    expect(check(app(GOOD), "fn main() {}").out).toMatch(/found no Tauri commands/);
    const none = check({ "src/app.ts": "export {};" });
    expect(none.code).toBe(1);
    expect(none.out).toMatch(/found no invoke\(\) calls/);
  });
});
