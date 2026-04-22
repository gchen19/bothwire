# MacTerm → BINATE Rename Plan

> **BINATE** — Binate Is Not Another Terminal Emulator.

This document is the execution plan for renaming the project from `MacTerm`
to `BINATE`. It is structured as an ordered sequence of phases, each of which
leaves the tree buildable, testable, and (from Phase 2 onward) runnable under
the new name. Each phase lists the files that change, the verification step
that must pass before moving on, and a rollback note.

Scope covers the Tauri app (`macterm-ui/`), the Rust CLI + MCP binaries, the
Python client package, the legacy Swift reference code (`MacTerm/`,
`MacTermCLI/`), documentation, and install scripts.

---

## 0. Decisions to lock in first

These choices ripple through every subsequent phase. Pin them before any code
changes — revisiting them mid-rename wastes work.

| Decision | Recommendation | Why |
|---|---|---|
| Display name | **BINATE** in marketing/README; **Binate** in prose and UI | "BINATE" reads as an acronym; "Binate" reads as a product |
| Type casing | `Binate` (`BinateApp`, `BinateCLI`, `BinateError`) | Standard PascalCase; avoid `BiNate` |
| Binary name | `binate` (CLI), `binate-mcp` (MCP server) | Matches `macterm`/`macterm-mcp` pattern |
| Crate/package names | `binate-ui` (Tauri), `binate` (Python) | 1:1 with old names |
| Bundle ID | **`com.georgechen.binate`** (both Swift + Tauri) | Keeps `com.georgechen.*` prefix → retains authorship; single ID across builds |
| Socket paths | `/tmp/binate-app.sock`, `/tmp/binate-{id}.sock` | Clean cut; see §Compat below |
| Config dir | `~/.config/binate/` | Clean cut |
| App-support dir | `~/Library/Application Support/Binate/` | macOS Swift side (legacy) |
| Env var | `BINATE_SOCKET` | Replaces `MACTERM_SOCKET` |
| Compat window | **No back-compat — clean cut** | Release notes document a one-time `mv` for existing users; no migration code path |
| GitHub repo slug | Rename **last** (`gchen19/MacTerm` → `gchen19/binate`) | GitHub redirects old URLs, but keep it for the end |

**Swift legacy code:** rename alongside the Tauri side for full
consistency. The Swift targets cannot be verified on Linux (no Xcode), so
Phase 1d ships untested on the authoring machine and gets a follow-up
smoke test on macOS before any Swift release.

---

## Risk model

The rename has four failure modes, ordered by blast radius:

1. **Build breakage** — package/crate/target names drift out of sync
   between `Cargo.toml`, `package.json`, `project.yml`, CI, and Homebrew.
   *Mitigation:* rename in-place within each manifest, then run the build
   before touching anything else.

2. **Socket mismatch** — a running old-named app listens on
   `/tmp/macterm-app.sock`, new-named CLI dials `/tmp/binate-app.sock`,
   nothing talks. Symptom is silent, looks like the app is frozen.
   *Mitigation:* Phase 2 renames CLI + app sockets in a single commit, and
   the release notes tell users to quit the app before upgrading.

3. **Config/state loss** — user data at `~/.config/macterm/` and
   `~/Library/Application Support/MacTerm/` becomes invisible to the
   renamed app. Profiles, macros, decoder plugins appear "gone."
   *Mitigation:* one-time migration commit (Phase 3) with either a
   startup-time `mv` shim or a documented manual step.

4. **External integrations stale** — Claude Desktop / Claude Code configs
   still reference the `macterm-mcp` binary and `"macterm"` MCP key; `pip
   install macterm` installs the old package name until PyPI is updated.
   *Mitigation:* Phase 4 + release notes. Do not expect any silent
   auto-migration for external configs.

---

## Phase 1 — Internal code symbols (green build, no behavior change)

**Goal:** rename types, struct names, target names, and Cargo/npm/Swift
package names. Socket paths, config paths, and user-facing strings stay on
the old names. Build must stay green after every commit.

### 1a. Tauri Rust crate

Files:
- `macterm-ui/src-tauri/Cargo.toml` — package `name = "binate-ui"`, bins
  `binate` + `binate-mcp` (binary *files* stay `macterm.rs` + `macterm_mcp.rs`
  for now — rename in 1c).
- `macterm-ui/src-tauri/Cargo.lock` — regenerates automatically.
- `macterm-ui/src-tauri/tauri.conf.json` — `productName`, `mainBinaryName`
  if present.
- `macterm-ui/package.json` — `"name": "binate-ui"`.
- `macterm-ui/package-lock.json` — regenerate via `npm install`.

Verify:
```
cd macterm-ui && npm install && npm run build
cd src-tauri && cargo build --bins
```

### 1b. Rust type / module renames inside the Tauri codebase

Rename any `struct MacTerm*`, `impl MacTerm*`, or module-level items whose
identifier contains `MacTerm`/`macterm`. Use `cargo check` after each batch.

Leave socket path string literals and user-visible strings alone — those move
in later phases.

### 1c. Rename binary source files

- `macterm-ui/src-tauri/src/bin/macterm.rs` → `binate.rs`
- `macterm-ui/src-tauri/src/bin/macterm_mcp.rs` → `binate_mcp.rs`
- Update `[[bin]]` `path =` entries in `Cargo.toml`.

Do 1c in its own commit so the rename shows up cleanly as a file rename in
git (use `git mv`).

### 1d. Swift side

- `project.yml` — `name`, `targets` keys, scheme references.
- `Package.swift` — `name`, `.target(name:)`, `.executableTarget(name:)`.
- `MacTerm/MacTermApp.swift` → `Binate/BinateApp.swift`, rename
  `struct MacTermApp` → `struct BinateApp`.
- `MacTermCLI/MacTermCLI.swift` → `BinateCLI/BinateCLI.swift`, rename
  `public struct MacTermCLI` → `public struct BinateCLI`.
- All `MacTerm*` type names in Swift sources.
- `MacTermTests/` → `BinateTests/`, `MacTermCLITests/` → `BinateCLITests/`.

Verify with `xcodegen generate && xcodebuild build` — but note the user is on
Linux without Xcode (per project memory), so this sub-phase ships untested on
the authoring machine and will need a follow-up on macOS.

### 1e. Python package rename

- `python/macterm/` → `python/binate/`
- `python/macterm/__init__.py`, `client.py` — type renames: `MacTerm` →
  `Binate`, `MacTermError` → `BinateError`, etc.
- `python/pyproject.toml` — `name = "binate"`.
- Any tests under `python/tests/`.

Verify: `cd python && pip install -e . && python -c "from binate import Binate"`.

**Phase 1 exit criterion:** `cargo build --bins`, `npm run build`, and
`pip install -e python/` all succeed. The app still spawns sockets at
`/tmp/macterm-*.sock` and reads `~/.config/macterm/`. External behavior
is unchanged.

---

## Phase 2 — Binary names and socket paths (clean cut)

**Goal:** the new binaries (`binate`, `binate-mcp`) listen/dial the new
socket paths (`/tmp/binate-*.sock`). Single atomic phase — do it all in one
commit.

Files:
- Every string literal `/tmp/macterm-app.sock` → `/tmp/binate-app.sock`.
- Every string literal `/tmp/macterm-{id}.sock` (or formatted equivalent)
  → `/tmp/binate-{id}.sock`.
- Every discovery glob (`/tmp/macterm-*.sock`) → `/tmp/binate-*.sock`.
- `MACTERM_SOCKET` env var → `BINATE_SOCKET` (ScriptEngine, Python client,
  docs).
- Test sockets in `*Tests.swift`, `*_tests.rs` — these use temp paths and
  can be bulk-renamed.

Inventory (from earlier survey):
- `macterm-ui/src-tauri/src/bin/macterm.rs` — 12 occurrences
- `MacTerm/Models/AppControlServer.swift` — 4 occurrences
- `MacTermCLI/MacTermCLI.swift` — 4 occurrences
- `scripts/generate-manpage.sh` — 3 occurrences
- docs (8 files) — touched in Phase 5, but keep in sync here to avoid
  stale example commands

Verify:
1. Kill any running old app/CLI (`pkill -f macterm`, `rm /tmp/macterm-*.sock`).
2. Launch the Tauri app fresh.
3. `binate sessions list` connects and returns a valid response.
4. `binate direct /dev/ttyUSB0` (or a virtual pty) opens a headless session.
5. Python: `from binate import Binate; Binate().status()`.
6. MCP smoke test per `docs/MCP-Server.md` test plan §1 (discovery).

Rollback: `git revert` the phase commit; old sockets resume working.

---

## Phase 3 — Config and data paths

**Goal:** `~/.config/binate/` and `~/Library/Application Support/Binate/`
are the new homes for persisted state.

Files:
- `MacTermCLI/CLIConfig.swift` — path constants.
- `macterm-ui/src-tauri/src/settings.rs` — path constants.
- Rust code that reads `modbus-clients.json`, `macros.json`,
  `settings.json` — update the directory.
- Swift code that reads `~/Library/Application Support/MacTerm/*`.

**Migration strategy — clean cut (decided).**

No code-level migration. Release notes instruct the user to run, once,
before launching the renamed build:

```
mv ~/.config/macterm ~/.config/binate
mv "~/Library/Application Support/MacTerm" "~/Library/Application Support/Binate"
```

No dual-path logic, no shim code to carry. If the directories don't get
moved, the app boots with defaults — no data loss, the old dirs stay on
disk untouched.

Verify:
- Fresh install (no pre-existing config dir) boots with defaults.
- With pre-migrated old dir, app picks up existing profiles/macros.
- `binate settings path` prints the new path.

---

## Phase 4 — Python client, MCP server, external integrations

**Goal:** published artifacts match the new name. External consumers
(Claude Desktop config, scripts that `import macterm`) update in lockstep.

### 4a. Python package publish

- Bump version in `pyproject.toml` (e.g. `0.x.0` → first Binate release).
- `pip install -e .` locally to confirm.
- Publishing to PyPI (if applicable) — new package name; old `macterm` PyPI
  entry cannot be reused. Add a note in the old project's README (if any)
  pointing at `binate`.

### 4b. MCP server tool surface

The MCP tool *names themselves* (e.g. `serial_connect`, `hex_dump`) do not
contain "macterm" — those stay. What changes:
- Server identity string returned by MCP `initialize` (look for it in
  `macterm_mcp.rs` → now `binate_mcp.rs`).
- Binary name `macterm-mcp` → `binate-mcp`.
- Example Claude Desktop config in `docs/MCP-Server.md` uses the key
  `"binate"` and the new binary path.
- Any tool *descriptions* that say "MacTerm" — update the prose.

### 4c. External config files the user must update by hand

These cannot be migrated programmatically — document them in the release
notes:

```jsonc
// ~/Library/Application Support/Claude/claude_desktop_config.json
{
  "mcpServers": {
    "binate": {                              // was "macterm"
      "command": "/path/to/binate-mcp"       // was /path/to/macterm-mcp
    }
  }
}
```

### 4d. Homebrew formula

- `HomebrewFormula/macterm-cli.rb` → `HomebrewFormula/binate.rb`
- Class `MactermCli` → `Binate`
- `url`, `head` URLs → new GitHub slug (cross-reference with Phase 6)
- `bin.install "macterm" => "binate"` style path corrections

---

## Phase 5 — Documentation and scripts

**Goal:** every mention in `docs/`, `README.md`, `CLAUDE.md`, the man page,
and the install/uninstall scripts matches the new name.

### 5a. Scripts

- `scripts/install-cli.sh` — binary discovery paths, completion install
  paths, user-facing echo messages.
- `scripts/uninstall-cli.sh` — same surfaces, plus the config-path note.
- `scripts/generate-manpage.sh` — all example invocations and socket paths.

### 5b. Man page

- `docs/macterm.1` → `docs/binate.1`
- Content: name, synopsis, socket paths, config path, every example command.

### 5c. Core docs

Update in this order (most-referenced first):
1. `README.md` — title, install instructions, feature list.
2. `CLAUDE.md` — architecture overview, build commands, socket/config paths,
   CLI command table, feature roadmap references.
3. `docs/MCP-Server.md` — full rewrite of server name, config examples,
   test plan.
4. `docs/CLI-Planning.md` — socket architecture references.
5. `docs/PythonScriptingBridge.md` — `from binate import Binate`, env var.
6. `docs/TauriMigration.md` — historical migration notes; update "current
   state" sections, leave history prose referencing MacTerm alone.
7. Everything else (`keyboard-shortcut-customization.md`,
   `CrossPlatform*.md`, `app-store-guidance.md`, `RouterFeatureDesign.md`,
   etc.) — bulk search-and-replace pass.

Leave historical references intact in docs that describe the migration
*from* MacTerm *to* something else (e.g. `TauriMigration.md`'s "MacTerm
was..." prose is informative history and should stay).

### 5d. Auto-memory

`.claude/projects/-home-user-MacTerm/memory/` — the directory name
contains the old project path and will change when the working directory
moves, but memory content still references "MacTerm." These are user-facing
notes to the agent, not code; the user can leave them or prune in a
separate pass. Out of scope for this rename.

---

## Phase 6 — Distribution and GitHub

**Goal:** the public-facing identity (GitHub repo, Homebrew tap, PyPI
listing) all point at `binate`.

Order matters here — GitHub repo rename breaks hardcoded URLs everywhere,
so do it *after* the Homebrew formula and any docs containing
`github.com/gchen19/MacTerm` have been updated to the new slug.

Sequence:
1. Grep the whole tree for `gchen19/MacTerm` and update every occurrence.
2. Rename the GitHub repo via the web UI: `MacTerm` → `binate`.
   (GitHub 301-redirects the old slug, but links in blog posts / external
   docs will be at the mercy of that redirect indefinitely.)
3. Update the local remote: `git remote set-url origin git@github.com:gchen19/binate.git`.
4. If publishing Homebrew, push the updated formula.
5. If publishing Python, upload to PyPI under the new name.

Verify:
- `git remote -v` shows the new URL.
- `git push` works.
- `brew install gchen19/tap/binate` installs cleanly on a test machine.

---

## Execution order at a glance

```
Phase 0  (decisions)       — lock naming, bundle ID, compat strategy
Phase 1  (symbols)         — crate/package/type renames, green build
Phase 2  (sockets)         — single-commit clean cut, end-to-end smoke
Phase 3  (paths)           — config + app-support dirs, migration doc
Phase 4  (externals)       — Python, MCP, Homebrew, Claude Desktop docs
Phase 5  (docs + scripts)  — READMEs, man page, install scripts
Phase 6  (distribution)    — GitHub repo rename, publish
```

Each phase is a PR. Phases 1, 3, 5 can each be split into several commits;
Phase 2 should be a single commit so the socket-path cutover is atomic.

---

## Smoke-test checklist (re-run after each phase)

| Check | Pass criterion |
|---|---|
| `cd macterm-ui && npm run build` | exits 0 |
| `cd macterm-ui/src-tauri && cargo build --bins` | exits 0 |
| `cd macterm-ui/src-tauri && cargo test` | all pass (known exclusion: `pty_session::test_shell_write_read` per build/test-quirks memory) |
| `cd macterm-ui && npm test` | vitest passes |
| Launch app, open serial session, type, disconnect | works |
| `./target/debug/binate sessions list` | JSON response |
| `./target/debug/binate direct /dev/ttyS0` (or socat pty) | opens headless session |
| MCP server handshake (`docs/MCP-Server.md` §1) | returns tool list |
| `pip install -e python/ && python -c "from binate import Binate"` | no error |

---

## What is explicitly out of scope

- **Renaming the worktree directory** `/home/user/MacTerm/` itself — do
  this in a single move at the very end, after Phase 6, or leave it and
  let the next clone pick up the new name.
- **Code-signing identity** changes on macOS — tied to the bundle ID
  decision; the Tauri signing flow will reissue certs on next build.
- **Search-engine indexing, backlinks, external blog references** — not
  something the rename plan can control; GitHub's 301 redirect is the only
  mitigation available.
- **Retroactively rewriting git history** to remove old names — don't.
  History is a log, not a product surface.
