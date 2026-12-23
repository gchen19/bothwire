import { resolve } from "node:path";
import { spawnSync } from "node:child_process";

const isWin = process.platform === "win32";

// The cargo target dir is NOT always `src-tauri/target`: a runner may redirect
// it via CARGO_TARGET_DIR or a `.cargo/config.toml` `build.target-dir` (the
// shared Windows box points cargo at a `C:\cargo-target\...` tree). Whoever
// consumes a built binary must resolve it from the SAME place cargo wrote it, or
// they drive a stale/absent binary — which has bitten us twice: tauri-driver
// launched a stale app binary (Tauri "asset not found: index.html", gh #92), and
// the coexistence spec looked for bothwire/bothwire-mcp under the default target
// while they were built into the redirected tree. Ask cargo for the
// authoritative `target_directory` (it accounts for both env + config), with the
// env var and then the conventional path as fallbacks.
export function cargoTargetDir(tauriRoot: string): string {
  try {
    const out = spawnSync(
      "cargo",
      ["metadata", "--no-deps", "--format-version", "1"],
      { cwd: tauriRoot, encoding: "utf8", shell: isWin, maxBuffer: 64 * 1024 * 1024 },
    );
    if (out.status === 0 && out.stdout) {
      const dir = JSON.parse(out.stdout).target_directory;
      if (dir) return dir;
    }
  } catch {
    /* fall through to defaults */
  }
  if (process.env.CARGO_TARGET_DIR) return resolve(process.env.CARGO_TARGET_DIR);
  return resolve(tauriRoot, "target");
}
