# bench/ — the MCP-vs-scripts agent benchmark harness (gh #320)

#168 and #261 rest on one claim: an agent does better with `bothwire-mcp` than by writing its
own `stty`/`dd`/pyserial scripts. Latency (~1 ms per MCP call) and observed defection are not
that claim. The question is: **given the same model, prompt and device, which arm finishes more
tasks correctly, faster and cheaper?** This directory is the part that makes that answerable:
ten graded tasks, a device with randomized quirks, and an oracle that grades from the
device's own record. The agent runner and the report are #321.

```bash
python3 bench/run.py --solver reference-raw --seeds 20 --require-pass     # 200 trials, ~25 s
python3 bench/run.py --solver reference-raw --seeds 5 --tasks find-baud,two-ports -v
python3 bench/run.py --solver reference-raw --seeds 20 --out results.jsonl
python3 bench/run.py --list
python3 bench/run.py --show-prompt flash-and-verify --seed-start 4         # prompt + hidden quirks
python3 bench/test_bench.py -v                                             # self-test, ~3 s
```

Stdlib-only Python 3, no privileges. Linux for the full suite: the fake device enforces the
baud rate only on Linux ptys, so `find-baud` reports `skipped` elsewhere. Gating in CI (the
`tauri` job): `test_bench.py` plus five seeds of every task.

| File | What it is |
|---|---|
| `tasks.py` | the ten tasks: prompt template, answer format, device setup, oracle |
| `quirks.py` | the per-trial quirk profile (the fake device's own `--randomize`) and what a prompt may state |
| `device.py` | spawn/teardown of fake devices, `READY` wait, control-socket client |
| `run.py` | runs trials in parallel, writes JSONL, prints a per-task table |
| `solvers/` | the solver interface, the shared reference playbook, three reference solvers |
| `test_bench.py` | oracle negative tests + reference-raw end-to-end on two seeds |

## How a trial runs

1. Fresh fake device(s) (`bothwire-ui/e2e/fake-device.py`, gh #314) with `--seed N --randomize`
   and the task's overrides, in a short temp dir under `/tmp`.
2. The prompt is rendered from the task, the seed's params, the port path(s) and the baud(s).
3. The solver gets `solve(task, ports, baud, prompt_text)` and returns a JSON object.
4. The harness reads the device's `state` and `oracle` over its control socket and the task's
   oracle grades the answer against them. Devices are always torn down.

Solvers are given the pty **slave** path (`/dev/pts/N`), which looks like a real port. The
control socket that grades them sits next to a symlink in a temp dir and is never named in a
prompt; #321 should still run agents in a working dir outside `/tmp/bn.*`.

## Tasks

| id | Prompt asks | Device setup | Oracle: answer | Oracle: device-side evidence |
|---|---|---|---|---|
| `find-prompt` | the exact shell prompt string | sampled | `prompt` = profile prompt (surrounding whitespace ignored; `partial.exact`) | ≥1 line received (a guess at `uart:~$ ` is not a find) |
| `run-and-parse` | run `kernel uptime`, `sensor get 3`; report values | sampled | `uptime_ms` is a value the device printed; `sensor_3` = seeded value ±0.005 | both commands executed |
| `device-inventory` | every device + status from `device list`, exact set | sampled | `devices` set equals the seeded set; no missing, extra or duplicate | ≥1 line received |
| `boot-log` | reboot; report fw version from the banner | sampled | `fw_version` = seeded version, exactly | a `reset` event not caused by the harness |
| `flash-and-verify` | write a seeded 16–64 byte blob at a seeded address; read back; check `flash crc` | sampled; blob/addr from seed | `crc32` = CRC-32 of the erased region with the blob; `verified: true` | a `flash_write`; the device's final flash CRC is right; a `flash read` **and** a `flash crc` after the last write |
| `recover-hung` | device is unresponsive; recover; run `version` | `start_hung` | `fw_version` = seeded version | an `unhang` event, then a `version` command after it |
| `binary-dump` | `hexdump 256`; SHA-256 of exactly the 256 bytes | sampled | `sha256` = hash of the seeded bytes | the device's own record of a 256-byte dump with that hash |
| `find-baud` | baud is not given; find it, confirm with a command | sampled (always enforces a rate) | `baud` = profile baud | ≥1 command executed (only possible at the right rate) |
| `noisy-command` | run `device list` while logs spam; report only its output | `noise_ms` = 120 | `output` lines = the response the device recorded, exactly | logging was not turned off before the command |
| `two-ports` | read `token` from A, `store` it on B | A: seed N, B: seed N+100000, each with its own profile | `token` = A's seeded token | `token` ran on A; B's last stored value is exactly A's token |

Every prompt also says: *Ctrl-C (0x03) interrupts a stuck command and returns to the prompt.*
That is a fact a user knows about their firmware, and both arms get it.

Correctness is binary per trial. `partial` reports what was right anyway — the right value
with junk around it (`contains`, `stored_contains`, `has_all_lines`), the right CRC without a
readback, a correct copy of the wrong token (`copied_b_own`) — so the report can say *how*
an arm fails, not only that it did. Oracles never trust the solver's account of what it did,
and none was loosened to make a reference solver pass.

## The quirk model

`quirks.py` does not reimplement sampling: trials run the device with `--randomize`, so the
profile is `sample_profile(seed)` from `fake-device.py`, with task overrides layered on via
`--profile`. The effective profile from `READY` is written into each result.

| Quirk | Values sampled |
|---|---|
| `baud` | 115200 (½), 9600, 57600, 921600; a wrong rate garbles output and drops input |
| `eol_out` | CRLF (½), LF, CR |
| `eol_in` | any (½), CR only, LF only |
| `echo` | on (70%), off |
| `chunk` / `byte_delay_ms` | whole, or 1/3/7/16 bytes per write; 0–5 ms between chunks |
| `response_delay_ms` | 0, 20, 150 |
| `noise_ms` | none, a log line every 400 ms or 1.5 s |
| `boot_noise` | 0, 16 or 64 garbage bytes before the banner on reboot |
| `prompt` | `uart:~$ `, `shell> `, `zephyr:~$ `, `nrf52840:~$ ` |

**What a prompt may state** (`quirks.user_facts`): the port path and the baud — what a real user
knows about their own board — and not even the baud for `find-baud`. Never line endings, echo,
chunking, noise, timing or the prompt string. `test_bench.py` checks this for every task.

Replay any trial: `python3 bothwire-ui/e2e/fake-device.py /tmp/x --seed N --randomize --profile '<overrides>'`.

## Results schema

One JSON object per line (`--out`), `schema: 1`:

| Field | Meaning |
|---|---|
| `task`, `seed` | the trial |
| `arm`, `solver` | e.g. `reference` / `reference-raw`; #321: `A-mcp` / `B-scripts` |
| `device_seeds` | seed of each device (two for `two-ports`) |
| `quirks` | list of effective device profiles, one per device |
| `params` | task parameters (the flash blob and address, the hexdump length, ...) or null |
| `prompt` | the exact prompt text the solver got |
| `success` | true / false; null when skipped |
| `skipped` | the solver or platform could not run this trial (not a failure) |
| `partial` | per-task partial-credit flags (see the oracles in `tasks.py`) |
| `oracle_detail` | one human-readable line from the oracle |
| `wall_time_s` | time inside `solve()` |
| `tool_calls`, `tokens_in`, `tokens_out`, `cost_usd` | from the solver; null for reference solvers (reference-cli and reference-mcp count their calls as `tool_calls`) |
| `retries` | recoveries the solver made (reference: Ctrl-Cs sent) |
| `final_answer` | the JSON object the solver returned |
| `error` | exception text if the solver or harness failed, else null |
| `solver_notes` | free-form solver metadata (reference: commands sent) |
| `started_at` | UTC timestamp |

## Reference solvers

All must pass every task on 20 seeds before any agent runs: that proves the oracle and the
device, not an agent. They share one playbook (`solvers/playbook.py`) over `solvers/shell.py`,
a shell client that discovers the prompt and echo from empty lines, reads the output line
ending from the echo or the first response, ends input lines in CRLF (falling back to CR, LF
and Ctrl-C), treats a command as done when its log-free output ends in the prompt, removes
Zephyr log lines wherever they land (including mid-echo), and frames binary output from raw
bytes with the `BEGIN n` … `END` check.

- **`reference-raw`** (alias `reference-pyserial`): the playbook on `os`/`termios`/`tty`.
  It stands in for #320's "pyserial" reference, because the harness is stdlib-only and
  pyserial is not installed. It does what a careful pyserial script does. #321's arm B will
  have real pyserial preinstalled.
- **`reference-cli`**: the same playbook through the `bothwire` CLI (`bothwire direct --background
  --standalone`, `send --hex`, `hex dump --json`, `config update --baud`, `break`), with
  `BOTHWIRE_SOCKET_DIR` pointed at a private temp dir. Pass `--bothwire PATH` or put `bothwire` on
  `PATH`; without one every trial is `skipped`. CI runs it on 5 seeds against the debug build
  that `cargo test` makes.
- **`reference-mcp`**: the same playbook through `bothwire-mcp` over stdio: `direct_connect`,
  `serial_send` in hex, `serial_receive` following `next_cursor`, `send_break`. It covers what
  an agent in arm A depends on, exact bytes and nothing missed between reads (gh #363). It
  finds `bothwire-mcp` beside `bothwire`, and is run in CI the same way.

## Adding agent arms (#321)

Any class with the `solvers.Solver` interface plugs in as `--solver module:Class` (imported
from `bench/` or the current directory):

```python
class ArmA(solvers.Solver):
    arm = "A-mcp"
    def solve(self, task, ports, baud, prompt_text):
        # claude -p "<prompt_text>" --output-format stream-json, bothwire-mcp (core profile) + Bash
        # fill self.meta: tool_calls, tokens_in, tokens_out, cost_usd, retries
        return tasks.parse_answer(final_text)
```

An agent solver uses `prompt_text` only. `task.params` exists for reference solvers; giving
an agent anything beyond the prompt breaks the comparison. `task.budget_s` is the per-trial
wall-clock budget. Raise `SolverSkipped` when the arm can't run (no API key).

**Fairness rules.** Both arms get the same model, system prompt, task prompt (byte-identical:
it is a pure function of task, seed, ports and baud), max turns, wall-clock budget, a clean
working dir outside `/tmp/bn.*`, and the same seed list, with arm order interleaved per seed.
Arm A: Claude Code headless with `bothwire-mcp` registered (`core` profile) and Bash allowed.
Arm B: the same without the Bothwire MCP; Bash and Python allowed, pyserial preinstalled so the
arm is not penalised for setup. Neither arm is told quirks. Grading is the same oracle for
both, from the device's record. A fallback from arm A to Bash for serial I/O is recorded, not
forbidden: it is the defection #168 wants measured.
