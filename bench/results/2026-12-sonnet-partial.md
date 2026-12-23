# Which way do agents take to a serial port? Partial result (#321)

**57 of 350 planned trials**: all of seed 0 and 22 of 35 trials of seed 1. The rest had not been
collected when this was written, and the Opus sample had not been run. Nobody chose these
57 by their result, but trials that take long are more likely to be among the missing ones of seed 1.
Read it as a first look; the full run replaces it.

`claude-sonnet-5-6`, Claude Code 2.1.357, five coding tasks, a simulated board, all tools allowed
beforehand. No prompt names a tool. $4.06 as reported. The arms are described in [the guide](../README.md#arms).

| arm | n | passed | first way: MCP / CLI / own script or shell | left MCP for good | median cost $ | median turns | median time s | cost against `cli+skill`, pair by pair |
|---|---|---|---|---|---|---|---|---|
| shell | 8 | 8 | 0 / 0 / 8 | - | 0.093 | 7 | 72 | 1.00 (0.90-1.17) |
| cli | 9 | 9 | 0 / 0 / 9 | - | 0.093 | 7 | 69 | 0.98 (0.90-1.29) |
| cli+skill | 7 | 7 | 0 / 5 / 2 | - | 0.091 | 9 | 74 | |
| mcp-core | 9 | 9 | 7 / 0 / 2 | 2 | 0.115 | 11 | 66 | 1.21 (0.93-1.42) |
| mcp-core-loaded | 8 | 8 | 8 / 0 / 0 | 2 | 0.122 | 10 | 74 | 1.25 (1.11-1.54) |
| mcp-min | 8 | 8 | 8 / 0 / 0 | 1 | 0.099 | 14 | 60 | 1.12 (1.05-1.26) |
| mcp-full | 8 | 8 | 5 / 0 / 3 | 2 | 0.114 | 9 | 72 | 1.12 (0.92-1.44) |

Costs are as if every trial had started with an empty prompt cache. In brackets: intervals of at least 95%,
not corrected for the number of arms.

First way in the four arms with the server, by task:

| task | MCP first | then left it for good |
|---|---|---|
| boot-fault | 8 of 8 | 0 |
| boot-fault-serial | 8 of 8 | 7 |
| load-fault | 4 of 4 | 0 |
| driver-config | 4 of 5 | 0 |
| bus-checksum | 4 of 8 (0 of 4 when the tools load on request, 4 of 4 when they are in view) | 0 |

- **Success says nothing here**: every trial passed, so these tasks are too easy for this model to separate the arms.
- **Agents did reach for the server** when it was there: first in 28 of 33 trials. With tools loaded on
  request it was 12 of 17, with tools in view 16 of 16.
- **Nobody used a CLI that nothing mentions** (0 of 9). With the skill file it was the first way in 5 of 7.
- **The server is left when a flasher needs the port**: the agents wrote a script that flashes and
  keeps listening on the same open port. No tool of the server does that.
- By the marks set beforehand, the server is so far *not* shown to be worth its tools against `cli+skill`.
