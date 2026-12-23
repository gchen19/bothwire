# Batch Script Execution — UX Concept

## Overview

Batch run allows users to execute multiple Python scripts sequentially against the current serial session. This is useful for automated test suites where multiple scripts need to run in order.

## Selection UI

A sheet presented from the "Batch Run..." button in the script list sidebar:

```
┌──────────────────────────────────────────┐
│  Batch Run Scripts                       │
├──────────────────────────────────────────┤
│  ☑  01_init.py                    ≡      │
│  ☑  02_configure.py               ≡      │
│  ☐  03_stress_test.py             ≡      │
│  ☑  04_verify.py                  ≡      │
│                                          │
│  [Select All]  [Select None]             │
├──────────────────────────────────────────┤
│  Options:                                │
│  ☑ Stop on first failure                 │
│  ☐ Clear log between scripts             │
│  Inter-script delay: [2] seconds         │
├──────────────────────────────────────────┤
│             [Cancel]  [Run 3 Scripts]    │
└──────────────────────────────────────────┘
```

- Checkboxes to include/exclude scripts
- Drag handles (≡) to reorder the execution queue
- Scripts are listed in their current sidebar order by default

## Options

| Option | Default | Description |
|--------|---------|-------------|
| Stop on first failure | On | Abort the queue if any script exits with non-zero code |
| Clear log between scripts | Off | Clear the log panel before each script starts |
| Inter-script delay | 2 seconds | Pause between scripts to allow hardware to settle |

## Execution

During batch execution, the script panel shows:

```
┌──────────────────────────────────────────┐
│  Batch: 2/4  [Running: 02_configure.py]  │
│  ████████░░░░░░░░░░░  40%   [Stop All]  │
├──────────────────────────────────────────┤
│  ✔ 01_init.py         — exit 0 (1.2s)   │
│  ▶ 02_configure.py    — running...       │
│  · 03_stress_test.py  — pending          │
│  · 04_verify.py       — pending          │
├──────────────────────────────────────────┤
│  [Log output for current script]         │
└──────────────────────────────────────────┘
```

- Progress bar showing overall completion (scripts completed / total)
- Per-script status: pending (·), running (▶), passed (✔), failed (✘), skipped (—)
- "Stop All" button aborts the current script and skips remaining

## Completion Summary

When the batch finishes (or is stopped), a summary appears:

```
Batch complete: 3 passed, 1 failed, 0 skipped
Total time: 14.3 seconds

  ✔ 01_init.py          exit 0   1.2s
  ✔ 02_configure.py     exit 0   3.1s
  ✘ 03_stress_test.py   exit 1   8.7s
  — 04_verify.py        skipped  —
```

## Failure Definition

A script is considered **failed** when:
- The Python process exits with a non-zero exit code
- The process is terminated (SIGTERM/SIGKILL) due to timeout or user action

A script is considered **passed** when:
- The Python process exits with code 0

Note: Script-level pass/fail assertions (via `bothwire.log_pass()` / `bothwire.log_fail()`) are informational only and do not affect the batch pass/fail determination. Only the exit code matters.

## Implementation Notes

- Reuse the existing `ScriptEngine` — call `reset()` then `runScript()` for each script in sequence
- The batch queue is ephemeral (not persisted) — it's built fresh each time from the sheet
- Batch execution should block the single-script run button
- The inter-script delay uses `Task.sleep` and respects cancellation
- Each script gets its own `receiveBuffer.clear()` call before starting
