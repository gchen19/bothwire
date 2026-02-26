#!/bin/bash
# =============================================================================
# Claude Code Review Helper — Review Overnight Run Results
# =============================================================================
# Usage:
#   ./scripts/review.sh                        # List all overnight runs
#   ./scripts/review.sh <plan-name>            # Show details for a run
#   ./scripts/review.sh <plan-name> --merge    # Merge the branch into current
#   ./scripts/review.sh <plan-name> --discard  # Remove worktree + branch
#
# Examples:
#   ./scripts/review.sh
#   ./scripts/review.sh auth-refactor
#   ./scripts/review.sh auth-refactor --merge
#   ./scripts/review.sh auth-refactor --discard
# =============================================================================

set -euo pipefail

RUNS_DIR=".claude-tasks/runs"
ACTION=""
PLAN_NAME=""

# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------
while [[ $# -gt 0 ]]; do
    case "$1" in
        --merge)    ACTION="merge"; shift ;;
        --discard)  ACTION="discard"; shift ;;
        --help|-h)  head -14 "$0" | tail -10; exit 0 ;;
        *)
            if [[ -z "$PLAN_NAME" ]]; then
                PLAN_NAME="$1"
            else
                echo "Error: Unexpected argument '$1'"
                exit 1
            fi
            shift
            ;;
    esac
done

# ---------------------------------------------------------------------------
# List mode — show all runs
# ---------------------------------------------------------------------------
if [[ -z "$PLAN_NAME" ]]; then
    if [[ ! -d "$RUNS_DIR" ]]; then
        echo "No overnight runs found. ($RUNS_DIR does not exist)"
        exit 0
    fi

    echo "Overnight Runs"
    echo "================================================================="

    found=false
    for run_dir in "$RUNS_DIR"/*/; do
        [[ -d "$run_dir" ]] || continue
        found=true

        name=$(basename "$run_dir")
        total=0
        completed=0
        failed=0

        for log in "$run_dir"/*.log; do
            [[ -f "$log" ]] || continue
            total=$((total + 1))
            task_id=$(basename "$log" .log)
            if [[ -f "$run_dir/$task_id.done" ]]; then
                completed=$((completed + 1))
            else
                failed=$((failed + 1))
            fi
        done

        # Determine status
        if [[ $total -eq 0 ]]; then
            status="empty"
        elif [[ $failed -gt 0 ]]; then
            status="FAILED ($failed/$total)"
        elif [[ $completed -eq $total ]]; then
            status="completed ($completed/$total)"
        else
            status="partial ($completed/$total)"
        fi

        # Timestamp from most recent log
        latest=""
        for log in "$run_dir"/*.log; do
            [[ -f "$log" ]] || continue
            ts=$(head -1 "$log" 2>/dev/null | cut -d' ' -f1)
            if [[ -n "$ts" && ("$ts" > "$latest" || -z "$latest") ]]; then
                latest="$ts"
            fi
        done

        # Worktree info
        branch=""
        if [[ -f "$run_dir/worktree_branch" ]]; then
            branch=$(cat "$run_dir/worktree_branch")
        fi

        printf "  %-30s  %-22s  %s\n" "$name" "$status" "${latest:-unknown}"
        if [[ -n "$branch" ]]; then
            printf "  %-30s  branch: %s\n" "" "$branch"
        fi
    done

    if [[ "$found" == false ]]; then
        echo "  (no runs found)"
    fi

    echo ""
    echo "Usage: ./scripts/review.sh <plan-name> for details"
    exit 0
fi

# ---------------------------------------------------------------------------
# Detail / action mode
# ---------------------------------------------------------------------------
RUN_DIR="$RUNS_DIR/$PLAN_NAME"

if [[ ! -d "$RUN_DIR" ]]; then
    echo "ERROR: Run not found: $RUN_DIR"
    echo "Available runs:"
    ls "$RUNS_DIR" 2>/dev/null || echo "  (none)"
    exit 1
fi

# Read worktree info
WORKTREE_PATH=""
WORKTREE_BRANCH=""
if [[ -f "$RUN_DIR/worktree_path" ]]; then
    WORKTREE_PATH=$(cat "$RUN_DIR/worktree_path")
fi
if [[ -f "$RUN_DIR/worktree_branch" ]]; then
    WORKTREE_BRANCH=$(cat "$RUN_DIR/worktree_branch")
fi

# ---------------------------------------------------------------------------
# Merge action
# ---------------------------------------------------------------------------
if [[ "$ACTION" == "merge" ]]; then
    if [[ -z "$WORKTREE_BRANCH" ]]; then
        echo "ERROR: No worktree branch found for this run."
        echo "       Was the run executed with --no-worktree?"
        exit 1
    fi

    echo "Merging branch: $WORKTREE_BRANCH"
    echo ""

    git merge "$WORKTREE_BRANCH"
    MERGE_EXIT=$?

    if [[ $MERGE_EXIT -ne 0 ]]; then
        echo ""
        echo "ERROR: Merge failed (conflicts?). Resolve and commit manually."
        exit 1
    fi

    echo ""
    echo "Merge successful. Cleaning up..."

    # Remove worktree if it exists
    if [[ -n "$WORKTREE_PATH" ]] && git worktree list | grep -q "$WORKTREE_PATH"; then
        git worktree remove "$WORKTREE_PATH" --force 2>/dev/null || true
    fi

    # Delete the branch
    git branch -D "$WORKTREE_BRANCH" 2>/dev/null || true

    echo "Done. Branch '$WORKTREE_BRANCH' merged and cleaned up."
    exit 0
fi

# ---------------------------------------------------------------------------
# Discard action
# ---------------------------------------------------------------------------
if [[ "$ACTION" == "discard" ]]; then
    echo "Discarding run: $PLAN_NAME"

    if [[ -n "$WORKTREE_PATH" ]] && git worktree list | grep -q "$WORKTREE_PATH"; then
        echo "  Removing worktree: $WORKTREE_PATH"
        git worktree remove "$WORKTREE_PATH" --force 2>/dev/null || true
    fi

    if [[ -n "$WORKTREE_BRANCH" ]]; then
        echo "  Deleting branch: $WORKTREE_BRANCH"
        git branch -D "$WORKTREE_BRANCH" 2>/dev/null || true
    fi

    echo "  Removing checkpoints: $RUN_DIR"
    rm -rf "$RUN_DIR"

    echo "Done."
    exit 0
fi

# ---------------------------------------------------------------------------
# Detail view (default)
# ---------------------------------------------------------------------------
echo "================================================================="
echo "Run: $PLAN_NAME"
echo "================================================================="

# Show plan goal if plan file exists
PLAN_FILE="scripts/plans/${PLAN_NAME}.json"
if [[ -f "$PLAN_FILE" ]]; then
    GOAL=$(PLAN_PATH="$PLAN_FILE" python3 -c "
import json, os
with open(os.environ['PLAN_PATH']) as f:
    print(json.load(f)['goal'])
" 2>/dev/null) && echo "Goal: $GOAL" || true
fi

if [[ -n "$WORKTREE_BRANCH" ]]; then
    echo "Branch: $WORKTREE_BRANCH"
fi
if [[ -n "$WORKTREE_PATH" ]]; then
    echo "Worktree: $WORKTREE_PATH"
fi
echo ""

# Per-task status
echo "Tasks:"
echo "-----------------------------------------------------------------"
for log in "$RUN_DIR"/*.log; do
    [[ -f "$log" ]] || continue
    task_id=$(basename "$log" .log)

    if [[ -f "$RUN_DIR/$task_id.done" ]]; then
        status="PASS"
    else
        status="FAIL"
    fi

    # Get timestamp
    started=$(head -1 "$log" 2>/dev/null | cut -d' ' -f1)
    printf "  %-6s %-30s  %s\n" "$status" "$task_id" "${started:-unknown}"
done
echo ""

# Git log for the branch
if [[ -n "$WORKTREE_BRANCH" ]]; then
    echo "Commits on $WORKTREE_BRANCH:"
    echo "-----------------------------------------------------------------"
    git log --oneline "main..${WORKTREE_BRANCH}" 2>/dev/null || echo "  (branch not found or no commits)"
    echo ""

    echo "Diff stats:"
    echo "-----------------------------------------------------------------"
    git diff --stat "main...${WORKTREE_BRANCH}" 2>/dev/null || echo "  (could not compute diff)"
    echo ""
fi

# Show last lines of failed task logs
has_failures=false
for log in "$RUN_DIR"/*.log; do
    [[ -f "$log" ]] || continue
    task_id=$(basename "$log" .log)
    if [[ ! -f "$RUN_DIR/$task_id.done" ]]; then
        if [[ "$has_failures" == false ]]; then
            echo "Failed task logs (last 20 lines each):"
            echo "-----------------------------------------------------------------"
            has_failures=true
        fi
        echo "--- $task_id ---"
        tail -20 "$log"
        echo ""
    fi
done

echo "Actions:"
echo "  Review:  cd $WORKTREE_PATH && git log --oneline"
echo "  Merge:   ./scripts/review.sh $PLAN_NAME --merge"
echo "  Discard: ./scripts/review.sh $PLAN_NAME --discard"
