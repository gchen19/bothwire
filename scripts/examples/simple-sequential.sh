#!/bin/bash
# =============================================================================
# Simple Sequential Task Runner for Claude Code
# =============================================================================
# Usage: ./scripts/examples/simple-sequential.sh
#
# Runs Claude Code tasks sequentially. If any task fails, the script stops.
# Recommended to run inside tmux/screen or with nohup.
#
# Example:
#   tmux new -s overnight
#   ./scripts/examples/simple-sequential.sh 2>&1 | tee claude-overnight.log
# =============================================================================

set -euo pipefail

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------
# Adjust these as needed for your project
WORKTREE_PATH="../my-worktree"          # Path to your git worktree
ALLOWED_TOOLS="Edit,Bash,Read"          # Tools Claude Code is allowed to use
MAX_TURNS=50                            # Max conversation turns per task

# Common context prepended to every task prompt
CONTEXT="You are working in a git worktree at ${WORKTREE_PATH}.
All changes should be made there, NOT in the main working directory.
Run tests after making changes to verify correctness.
Commit your work with a descriptive commit message when the task is complete."

# ---------------------------------------------------------------------------
# Helper
# ---------------------------------------------------------------------------
run() {
    local description="$1"
    echo ""
    echo "================================================================="
    echo "$(date '+%Y-%m-%d %H:%M:%S') — Starting: $description"
    echo "================================================================="

    claude -p "${CONTEXT}

TASK: ${description}" \
        --allowedTools "${ALLOWED_TOOLS}" \
        --max-turns "${MAX_TURNS}"

    echo "$(date '+%Y-%m-%d %H:%M:%S') — Completed: $description"
}

# ---------------------------------------------------------------------------
# Tasks — edit these to match your work items
# ---------------------------------------------------------------------------

run "Task 1: <describe the first task in detail>
- Specific files to touch: ...
- Expected outcome: ...
- Verification: run 'make test' or 'npm test' and ensure all pass"

run "Task 2: <describe the second task in detail>
- This depends on Task 1 being complete
- Specific files to touch: ...
- Expected outcome: ...
- Verification: ..."

run "Task 3: <describe the third task in detail>
- This depends on Task 2 being complete
- Specific files to touch: ...
- Expected outcome: ...
- Verification: ..."

# ---------------------------------------------------------------------------
echo ""
echo "$(date '+%Y-%m-%d %H:%M:%S') — All tasks completed successfully!"
