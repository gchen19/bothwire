#!/bin/bash
# =============================================================================
# Phased Task Runner for Claude Code (Sequential + Parallel)
# =============================================================================
# Usage: ./scripts/examples/phased-runner.sh [--reset] [--reset-from PHASE]
#
# Features:
#   - Tasks organized into sequential phases
#   - Tasks within a phase can run in parallel
#   - Fail-fast: if any task in a phase fails, the script stops
#   - Resumable via checkpoints
#   - Per-task logs
#
# Example:
#   tmux new -s overnight
#   ./scripts/examples/phased-runner.sh 2>&1 | tee claude-overnight.log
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
            exit 1
            ;;
    esac
done

mkdir -p "$CHECKPOINT_DIR"

if [[ "$RESET_ALL" == true ]]; then
    echo "Clearing all checkpoints..."
    rm -f "$CHECKPOINT_DIR"/*.done "$CHECKPOINT_DIR"/*.log
fi

if [[ -n "$RESET_FROM" ]]; then
    echo "Clearing checkpoints from phase $RESET_FROM onward..."
    for f in "$CHECKPOINT_DIR"/*.done; do
        [[ -f "$f" ]] || continue
        phase_num=$(basename "$f" .done | cut -d'-' -f1)
        if [[ "$phase_num" -ge "$RESET_FROM" ]]; then
            rm -f "$f"
            rm -f "${f%.done}.log"
        fi
    done
fi

# ---------------------------------------------------------------------------
# Task runner (single task)
# ---------------------------------------------------------------------------
run_task() {
    local task_id="$1"
    local description="$2"

    if [[ -f "$CHECKPOINT_DIR/$task_id.done" ]]; then
        echo "SKIP $task_id (already completed)"
        return 0
    fi

    echo "$(date '+%H:%M:%S') — [$task_id] Starting"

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
        echo "DONE $(date '+%H:%M:%S') — [$task_id] Completed"
    else
        echo "FAIL $(date '+%H:%M:%S') — [$task_id] FAILED (log: $logfile)"
        return 1
    fi
}

# ---------------------------------------------------------------------------
# Phase runner — runs tasks in parallel, waits for all, fails if any fail
# ---------------------------------------------------------------------------
run_phase() {
    local phase_name="$1"
    shift
    # Remaining args are pairs: task_id "description" task_id "description" ...

    echo ""
    echo "================================================================="
    echo "$(date '+%Y-%m-%d %H:%M:%S') — Phase: $phase_name"
    echo "================================================================="

    local pids=()
    local task_ids=()

    while [[ $# -ge 2 ]]; do
        local task_id="$1"
        local description="$2"
        shift 2

        run_task "$task_id" "$description" &
        pids+=($!)
        task_ids+=("$task_id")
    done

    # Wait for all tasks in this phase
    local failed=false
    for i in "${!pids[@]}"; do
        if ! wait "${pids[$i]}"; then
            echo "FAIL: Task ${task_ids[$i]} failed in phase '$phase_name'"
            failed=true
        fi
    done

    if [[ "$failed" == true ]]; then
        echo ""
        echo "ERROR: Phase '$phase_name' had failures. Stopping."
        echo "   Fix issues and re-run to resume."
        exit 1
    fi

    echo "Phase '$phase_name' complete"
}

# ===========================================================================
# Define your phases and tasks below
#
# Phase: runs all its tasks in parallel, then waits for all to complete
#         before moving to the next phase.
#
# If a phase has only one task, it's effectively sequential.
#
# Task ID format: PP-NN (phase number - task number) for clean sorting.
# ===========================================================================

# --- Phase 1: Foundation (sequential — single task) -----------------------
run_phase "Foundation — Core Refactor" \
    "01-01-refactor" \
    "Refactor the auth module to use dependency injection.
- Files: src/auth/*.ts
- Extract database dependency into an interface
- Update all callers
- Verification: run 'npm test' and ensure all pass"

# --- Phase 2: Independent work (parallel) ---------------------------------
run_phase "Build on refactor — Tests & Docs" \
    "02-01-tests" \
    "Add integration tests for the refactored auth module.
- Add tests in tests/integration/auth/
- Cover: login, logout, token refresh, permission checks
- Verification: run 'npm test'" \
    \
    "02-02-docs" \
    "Update API documentation for the auth changes.
- Update docs/api/auth.md
- Update OpenAPI spec if present
- Verification: run 'npm run docs:build' if available"

# --- Phase 3: Final integration (sequential — depends on phase 2) ---------
run_phase "Final Integration" \
    "03-01-integration" \
    "Run the full test suite and fix any remaining issues.
- Run 'npm test' and 'npm run lint'
- Fix any failures introduced by earlier tasks
- Create a summary commit with all changes"

# ===========================================================================
echo ""
echo "================================================================="
echo "$(date '+%Y-%m-%d %H:%M:%S') — All phases completed!"
echo "================================================================="
echo ""
echo "Task logs:"
for f in "$CHECKPOINT_DIR"/*.log; do
    [[ -f "$f" ]] && echo "  $f"
done
