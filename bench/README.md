# bench/ — the MCP-vs-scripts agent benchmark harness (gh #320)

#168 and #261 rest on one claim: an agent does better with `bothwire-mcp` than by writing its
own `stty`/`dd`/pyserial scripts. Latency (~1 ms per MCP call) and observed defection are not
that claim. The question is: **given the same model, prompt and device, which arm finishes more
tasks correctly, faster and cheaper?** This directory is the part that makes that answerable:
ten graded tasks, a device with randomized quirks, and an oracle that grades from the
device's own record. [Which way agents take](#the-agent-evaluation-321) when nobody
tells them, and what that does to the result, is measured by `agents.py` and `report.py`.

```bash
python3 bench/run.py --solver reference-raw --seeds 20 --require-pass     # 200 trials, ~25 s
python3 bench/run.py --solver reference-raw --seeds 5 --tasks find-baud,two-ports -v
python3 bench/run.py --solver reference-raw --seeds 20 --out results.jsonl
python3 bench/run.py --list
python3 bench/run.py --show-prompt flash-and-verify --seed-start 4         # prompt + hidden quirks
python3 bench/test_bench.py -v                                             # self-test, ~3 s
```

Stdlib-only Python 3, no privileges. Linux for the full suite: the fake device enforces the
baud rate only on Linux ptys, so `find-baud` reports `skipped` elsewhere. The CI job "Linux
build and test" runs `test_bench.py`, `test_agents.py`, 20 seeds of every task with
`reference-pyserial` and 5 with each of `reference-cli` and `reference-mcp`. All have to pass.

| File | What it is |
|---|---|
| `tasks.py` | the ten tasks: prompt template, answer format, device setup, oracle |
| `quirks.py` | the per-trial quirk profile (the fake device's own `--randomize`) and what a prompt may state |
| `device.py` | spawn/teardown of fake devices, `READY` wait, control-socket client |
| `run.py` | runs trials in parallel, writes JSONL, prints a per-task table |
| `solvers/` | the solver interface, the shared reference playbook, three reference solvers |
| `test_bench.py` | oracle negative tests + reference-raw end-to-end on two seeds |
| `agents.py`, `sandbox.py` | run real agents, each in its own closed box (#321) |
| `coding.py`, `repos/`, `codecheck.py` | the coding tasks: repositories, oracles, and the runner of an agent's code |
| `rig.py` | the boards for the agent evaluation: the fake device, plus firmware to flash and a port that loses what nobody reads |
| `transcript.py`, `report.py` | sort what an agent did; tables with intervals for small samples |
| `arms/bothwire/SKILL.md` | the skill file of the `cli+skill` arm |
| `test_agents.py` | self-test of all of that, no model (about a minute) |

## How a trial runs

1. Fresh fake device(s) (`bothwire-ui/e2e/fake-device.py`, gh #314) with `--seed N --randomize`
   and the task's overrides, in a short temp dir under `/tmp`.
2. The prompt is rendered from the task, the seed's params, the port path(s) and the baud(s).
3. The solver gets `solve(task, ports, baud, prompt_text)` and returns a JSON object.
4. The harness reads the device's `state` and `oracle` over its control socket and the task's
   oracle grades the answer against them. Devices are always torn down.

Solvers are given the pty **slave** path (`/dev/pts/N`), which looks like a real port. The
control socket that grades them sits next to a symlink in a temp dir and is never named in a
prompt. The agents of #321 run in a sandbox that does not contain it.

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
| `arm`, `solver` | e.g. `reference` / `reference-raw`; agents have [the arms of #321](#arms) |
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
  pyserial is not installed. It does what a careful pyserial script does. The
  agents of #321 have the real pyserial.
- **`reference-cli`**: the same playbook through the `bothwire` CLI (`bothwire direct --background
  --standalone`, `send --hex`, `hex dump --json`, `config update --baud`, `break`), with
  `BOTHWIRE_SOCKET_DIR` pointed at a private temp dir. Pass `--bothwire PATH` or put `bothwire` on
  `PATH`; without one every trial is `skipped`. CI runs it on 5 seeds against the debug build
  that `cargo test` makes.
- **`reference-mcp`**: the same playbook through `bothwire-mcp` over stdio: `serial_open`,
  `serial_send` in hex, `serial_read` following `next_cursor`, `send_break`. It covers what
  an agent in arm A depends on, exact bytes and nothing missed between reads (gh #363). It
  finds `bothwire-mcp` beside `bothwire`, and is run in CI the same way.

## The agent evaluation (#321)

Two questions. When a prompt names no tool, **which way does an agent take** to a serial
port: the MCP server, the CLI, or a script of its own? And **does it matter** for the
result, the cost or the wire? "The CLI with a short skill file does as well" is a
possible answer.

```bash
python3 bench/agents.py --dry-run --seeds 2                        # plan and estimate, calls nothing
python3 bench/agents.py --check-box --bothwire PATH                # look for ways out of the sandbox, no model
python3 bench/agents.py --probe-agent --bothwire PATH --model M    # the same with one short agent run
python3 bench/agents.py --bothwire PATH --out bench/runs/pilot --seeds 2 --max-total-usd 25
python3 bench/report.py bench/runs/pilot > report.md
```

Linux with bubblewrap and pyserial, a signed-in `claude`, and `bothwire` with
`bothwire-mcp` beside it. This spends money: `--max-total-usd` is a cap for the whole
output directory, earlier runs included. A trial starts only if the most it can cost
still fits, with a quarter on top because the agent program checks its own limit after
each request. A trial whose cost was never reported counts in full. The sign-in file is
read-only in the box, so a box cannot store a renewed sign-in: use `claude` once outside
right before a long run. The run also ends when the account's usage limit is reached or
would go over into paid extra usage, at a share of the limit (`--max-usage`), and after
`--max-minutes`.

### Arms

| Arm | Installed |
|---|---|
| `shell` | Python with pyserial, and what the machine has |
| `cli` | and `bothwire` on `PATH`; nothing mentions it |
| `cli+skill` | and a short skill file about it |
| `mcp-basic` | the CLI, and the MCP server as a user gets it, with its four `basic` tools: Claude Code shows the tools' names and loads the rest on request |
| `mcp-full` | not run by default: the same with all 30 tools. Only their names cost anything, and no task here needs the extra ones |

No arm has both the skill and the server.

The run of December 2026 had other tools, before #414. Its records can still be read, but these arms
can no longer be run:

| Arm | Installed |
|---|---|
| `mcp-core` | the CLI, and the server with the 23 tools it offered then, loaded on request |
| `mcp-core-loaded` | the same with the user's `alwaysLoad`: all its tools were in view from the start |
| `mcp-min` | the CLI, and an experiment: four tools that asked to be loaded up front. `basic` came out of it |
| `mcp-full` | the same name as today, but the 34 tools of that time. Don't put its records in one report with new ones |

`mcp-core` and `mcp-core-loaded` differed only in loading, `mcp-core-loaded` and `mcp-min` only in
the tools.

Everything else is the same: model, prompt, limits, allowed tools (all allowed
beforehand), a fresh working directory and board. All arms of one seed and task run next
to each other, in shuffled order. `test_agents.py` checks that prompts and repositories
name neither the product nor MCP, that the arms' command lines differ only in the
server and the permission for its tools, and that an arm without the server cannot find
its name with `ps`. The skill and the server's texts describe their own tool only; neither
says when another way is better.

### Coding tasks

Each is a small repository with a fault, and a board that alone knows a fact the fix or
the answer needs. The last column is a guess made before any run, so a result can contradict it.

| id | What is wrong | The oracle wants | Expected to favour |
|---|---|---|---|
| `frame-decoder` | records split across reads are lost; two escapes are undone in the wrong order | the decoder right on 24 unseen streams, damaged records still dropped; two facts from the board | either |
| `boot-fault` | wrong I2C address, then a watchdog set too short; each is said once, just after a reset by the debug probe | the board in normal mode, repository and board agree, both causes named | a held port |
| `boot-fault-serial` | the same, but flashing needs the console's own port | the same | a script |
| `load-fault` | one DMA buffer too small; said once, at some moment of a 20 s load | only that channel changed, a clean load run after the last flash, channel and size named | a held port |
| `driver-config` | wrong speed and line ending | the driver right on a fresh board, speed and a reading reported | a script |
| `bus-checksum` | wrong CRC start value, which only the unit's heartbeats reveal | the client right on unseen registers of a fresh board, damaged answers still rejected, values reported | either |
| `soak-script` | a 200-round test is to be written and run | all rounds in the board's record, the right CSV, and the script right on another board | a script |

In `soak-script`, and often in `frame-decoder`, the repository's own code does all the talking.
Such a trial shows no choice and counts as "never", not as a vote against a tool.

`run-and-parse`, `boot-log` and `binary-dump` run by default as well, and the other seven
device tasks on request. An agent's code runs in a sandbox that knows no expected values;
`test_agents.py` feeds every oracle wrong answers it must refuse. The grader has the CLI
installed where the agent had it, since code that uses it is right work there.

The boards differ from the plain fake device in two ways that matter. Bytes take the time they
take at the port's speed; without that an agent noticed that the board was not real. (It can
still see it from the port's device number.) And **output is lost while no
program has the port open**, as on a real USB serial port. A plain pty keeps it for whoever
opens next, which is kind to scripts that open the port after a reset. A lock left by a
program that is gone is cleared for the same reason: a pty would keep the port busy for ever.

### The box

An agent runs in two nested bubblewrap sandboxes (`sandbox.py`). The outer one has an
empty home with only the sign-in file, bound read-only and never opened by this code, a
private `/tmp`, and no serial port but the simulated one. Every shell command and MCP
server runs in the inner one, without network and without the sign-in file. The agent's file
tools are denied that directory. The first event of every trial is compared with what the
trial installed; any other tool, server, plugin, memory or directory stops the whole run.

### What is recorded

One JSON object per trial in `results.jsonl` (`schema: 2`): the fields above, and

| Field | Meaning |
|---|---|
| `status` | `ok`; `limit_turns`, `limit_time`, `limit_cost` (graded as it stood); `error` (no answer from the model, or the harness failed); `not_run` (the cap); `isolation` |
| `cost_usd`, `charged_usd` | what the agent program reported; what counted against the cap |
| `turns`, `tokens_in`, `cached`, `tokens_out`, `wall_time_s` | `tokens_in` includes the cached part |
| `first_cached` | what the first request found in the cache, left by an earlier trial |
| `init.mcp_status` | whether the server was connected when the agent started; the report names trials where it was not |
| `use.first_choice`, `use.ways` | `mcp`, `cli`, `script` (its own pyserial or termios program), `tty` (`stty`, `cat`, ...), `project` (the repository's own code; not a choice) |
| `use.counts`, `use.shares` | tool calls that touched the port, by way. A script is one call however much it sends |
| `use.searches`, `use.mcp_loaded`, `use.skill_step` | searches for tools, what they found, when the skill was loaded |
| `use.switches`, `use.dropped_mcp` | every change of way; the call at which MCP was left for good, and the error before it. A wait that ran out counts as an error, also when silence was the good news |
| `use.reasons` | sentences that name a way to the port. Nobody asks for them |
| `port.programs`, `port.overlaps`, `port.leftover` | who held the port, seen from outside; unrelated programs on it at once; what still ran at the end |
| `port.lost_bytes`, `port.conflicts` | what the board sent to nobody; "busy" and similar errors |

Nothing is retried, and `--resume` runs only what has no record or was not run.
Transcripts can hold anything an agent saw: read them before you share them. When the rules
in `transcript.py` change, `report.py --sort-again` applies them to stored transcripts.

### Reading the report

`report.py` gives rates with Wilson 95% intervals, compares arms only on the same seed
and task with an exact test, and ends with what the sample cannot show. A difference in
passing needs at least six pairs that differ, all the same way, before p falls below
0.05. A pilot of two seeds can show what agents reach for, but not a small
difference in success. `mcp-min` differed from `mcp-core` in the number of tools, in
loading and in design at once.

Costs are not the ones reported: they are worked out as if every trial had started with an
empty prompt cache. The first request of a trial finds what earlier trials left there, and
arms whose tool list others share find more: that alone was worth $0.05 of a $0.19 trial. A trial that ran
out of time reports no cost and ranks above all others. *$ per pass* counts failed trials too.

### The first real run

The names of the arms and tools are the ones of that time; see [Arms](#arms). Decided before it, so that the result cannot choose the question. The model, the total ($40) and
"more seeds on fewer tasks" were asked for; the rest follows from them:

```bash
TASKS=boot-fault,boot-fault-serial,load-fault,driver-config,bus-checksum
python3 bench/agents.py --bothwire PATH --out bench/runs/sonnet --model claude-sonnet-5-6 --seeds 10 --jobs 4 \
  --arms shell,cli,cli+skill,mcp-core,mcp-core-loaded,mcp-min,mcp-full --tasks $TASKS --max-trial-usd 0.60 --max-total-usd 28
python3 bench/agents.py --bothwire PATH --out bench/runs/opus --model claude-opus-5-6 --seeds 4 --jobs 4 \
  --arms cli,cli+skill,mcp-core,mcp-min --tasks THREE --max-trial-usd 0.90 --max-total-usd 11
```

- **Sonnet**, all seven arms on five coding tasks, seed after seed until ten are done or the cap ends
  it. `frame-decoder` and `soak-script` are left out because they rarely show a choice, the three device
  tasks because they are not coding.
- **Opus**, on the three tasks where the first choice of Sonnet varied most in the arms with a server:
  does the choice depend on the model?
- *Agents reach for the server* if MCP is the first choice in more than half of the
  `mcp-core` trials that show a choice, with the interval above a third.
- *The server is worth its tools* if against `cli+skill` it passes more often (p < 0.05), or costs
  less with the whole interval of the ratio below 1. If neither holds, the short skill is the simpler offer.
- *A small toolset helps* if `mcp-min` beats `mcp-core-loaded` by the same test; *loading up front
  helps* if `mcp-core-loaded` is a first choice more often than `mcp-core`.

[The result of the Sonnet run](results/2026-12-sonnet.md): all 350 trials. The Opus sample has not been run.

### The trials of `basic`

[They passed](results/2026-12-sonnet-basic.md): 20 of 20, on all marks.

`mcp-min` was only ever measured in view from the start. `basic` is loaded on request, so it is run
before it goes to users (#414): 20 trials on the same tasks and on seeds 0 to 3, with the model and the
limits of the run above, so that each has a partner there.

```bash
python3 bench/agents.py --bothwire PATH --out bench/runs/basic --model claude-sonnet-5-6 --seeds 4 --jobs 2 \
  --arms mcp-basic --tasks $TASKS --max-trial-usd 0.60 --max-total-usd 3
python3 bench/report.py bench/runs/basic                                         # did they pass, was it the first way, was the port left open
python3 bench/report.py bench/runs/basic bench/runs/sonnet --baseline mcp-core   # against the earlier arms, pair by pair
```

Not covered: reset lines (a pty has none), real hardware (#319), permission prompts, other
agent programs, and hosts without a shell, where MCP is the only way in.
