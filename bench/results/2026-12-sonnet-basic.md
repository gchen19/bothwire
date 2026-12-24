# The four `basic` tools, loaded on request (#414)

20 trials: `mcp-basic`, the five coding tasks, seeds 0 to 3. `claude-sonnet-5-6` and Claude Code 2.1.357, as in
[the Sonnet run](2026-12-sonnet.md), whose trials on the same tasks and seeds are the partners here. $1.66 as reported.
The marks were written down in #414 before the run.

| mark | asked for | result |
|---|---|---|
| passed | at least 19 of 20 | 20 |
| the server is the first way to the port, `bus-checksum` left out | at least 14 of 16 | 16 |
| programs left holding the port | at most 1 of 20 | 0 |

Against the same 20 tasks and seeds:

| arm | passed | first way MCP | left holding the port | median cost $ | median turns | median time s |
|---|---|---|---|---|---|---|
| `mcp-basic` (4 tools) | 20 | 20 | 0 | 0.111 | 15 | 65 |
| `mcp-core` (the old default, 23 tools) | 20 | 17 | 0 | 0.113 | 11 | 61 |
| `mcp-min` (the prototype, 4 tools, always in view) | 20 | 20 | 3 | 0.101 | 14 | 57 |
| `cli+skill` | 20 | 0 | 3 | 0.091 | 9 | 88 |

- **Cost and time are about the same as with the old default**: 1.01 times the cost (0.96-1.15) and 1.08 times the time
  (0.93-1.33), pair by pair. The agents took more turns, 1.35 times (1.07-1.50). Costs assume an empty prompt cache.
- **On `bus-checksum` the server was first in 4 of 4**, where the old default had 1 of 4. Four trials are too few to rely on.
- **No call to the four tools failed**, in 167 calls.
- **Trying several speeds:** one of the four `driver-config` agents changed the speed on the open port. The others closed and
  opened it each time. The text of `baud` now says that this is not needed. That change came after the run and is not measured.
- **Leaving the server:** 3 of 4 on `boot-fault-serial`, where the flasher needs the console's port, as with the old default.

This shows that the smaller default does no harm in these tasks. It does not show that it makes agents better: everybody passed,
with every setup. One model, one agent program, a simulated board, all tools allowed beforehand.
