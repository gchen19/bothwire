#!/bin/bash
# =============================================================================
# Checkpoint Task Runner for Claude Code
# =============================================================================
# Usage: ./scripts/examples/checkpoint-runner.sh [--reset] [--reset-from TASK_ID]
#
# Features:
#   - Fail-fast: stops at first failure
#   - Resumable: re-run the script and completed tasks are skipped
#   - Per-task logs in .claude-tasks/
#   - --reset: clear all checkpoints and start fresh
#   - --reset-from TASK_ID: re-run from a specific task onward
#
# Example:
#   tmux new -s overnight
#   ./scripts/examples/checkpoint-runner.sh 2>&1 | tee claude-overnight.log
#
#   # Fix an issue, then resume:
#   ./scripts/examples/checkpoint-runner.sh
#
#   # Re-run from task 03 onward:
#   ./scripts/examples/checkpoint-runner.sh --reset-from 03
# =============================================================================

set -uo pipefail

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------
WORKTREE_PATH="../my-worktree"
ALLOWED_TOOLS="Edit,Bash,Read"
MAX_TURNS=50
CHECKPOINT_DIR=".claude-tasks"

CONTEXT="You are working in a git worktree at ${WORKTREE_PATH}.
All changes should be made there, NOT in the main working directory.
Run tests after making changes to verify correctness.
Commit your work with a descriptive commit message when the task is complete."

# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------
RESET_ALL=false
RESET_FROM=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --reset)
            RESET_ALL=true
            shift
            ;;
        --reset-from)
            RESET_FROM="$2"
            shift 2
            ;;
        *)
            echo "Unknown option: $1"
            echo "Usage: $0 [--reset] [--reset-from TASK_ID]"
            exit 1
            ;;
    esac
done

# ---------------------------------------------------------------------------
# Checkpoint management
# ---------------------------------------------------------------------------
mkdir -p "$CHECKPOINT_DIR"

if [[ "$RESET_ALL" == true ]]; then
    echo "Clearing all checkpoints..."
    rm -f "$CHECKPOINT_DIR"/*.done "$CHECKPOINT_DIR"/*.log
fi

if [[ -n "$RESET_FROM" ]]; then
    echo "Clearing checkpoints from task $RESET_FROM onward..."
    for f in "$CHECKPOINT_DIR"/*.done; do
        [[ -f "$f" ]] || continue
        task_num=$(basename "$f" .done | grep -oE '^[0-9]+')
        if [[ "$task_num" -ge "$RESET_FROM" ]]; then
            rm -f "$f"
            rm -f "${f%.done}.log"
        fi
    done
fi

# ---------------------------------------------------------------------------
# Task runner
# ---------------------------------------------------------------------------
run_task() {
    local task_id="$1"
    local description="$2"

    # Skip if already completed
    if [[ -f "$CHECKPOINT_DIR/$task_id.done" ]]; then
        echo "SKIP $task_id (already completed)"
        return 0
    fi

    echo ""
    echo "================================================================="
    echo "$(date '+%Y-%m-%d %H:%M:%S') — [$task_id] Starting"
    echo "================================================================="
    echo "$description" | head -1
    echo ""

    local logfile="$CHECKPOINT_DIR/$task_id.log"
    echo "$(date -Iseconds) STARTED" > "$logfile"
    echo "--- PROMPT ---" >> "$logfile"
    echo "$description" >> "$logfile"
    echo "--- OUTPUT ---" >> "$logfile"

    if claude -p "${CONTEXT}

TASK: ${description}" \
        --allowedTools "${ALLOWED_TOOLS}" \
        --max-turns "${MAX_TURNS}" \
        >> "$logfile" 2>&1; then

        touch "$CHECKPOINT_DIR/$task_id.done"
        echo "$(date -Iseconds) COMPLETED" >> "$logfile"
        echo "DONE $(date '+%Y-%m-%d %H:%M:%S') — [$task_id] Completed"
    else
        echo "$(date -Iseconds) FAILED (exit code: $?)" >> "$logfile"
        echo ""
        echo "FAIL $(date '+%Y-%m-%d %H:%M:%S') — [$task_id] FAILED"
        echo "   Log: $logfile"
        echo "   Fix the issue and re-run this script to resume."
        exit 1
    fi
}

# ---------------------------------------------------------------------------
# Tasks — edit these to match your work items
#
# Task IDs should be zero-padded numbers so they sort correctly.
# The description is the full prompt sent to Claude Code.
# ---------------------------------------------------------------------------

run_task "01-refactor" \
"Refactor the auth module to use dependency injection.
- Files: src/auth/*.ts
- Extract the database dependency into an interface
- Update all callers
- Verification: run 'npm test' and ensure all tests pass"

run_task "02-add-tests" \
"Add integration tests for the refactored auth module.
- Depends on: the DI refactor from the previous step
- Add tests in tests/integration/auth/
- Cover: login, logout, token refresh, permission checks
- Verification: run 'npm test' — all new tests should pass"

run_task "03-update-docs" \
"Update the API documentation to reflect auth changes.
- Update docs/api/auth.md
- Update the OpenAPI spec if one exists
- Verification: run 'npm run docs:build' if available"

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
echo ""
echo "================================================================="
echo "$(date '+%Y-%m-%d %H:%M:%S') — All tasks completed!"
echo "================================================================="
echo ""
echo "Task logs:"
for f in "$CHECKPOINT_DIR"/*.log; do
    [[ -f "$f" ]] && echo "  $f"
done
