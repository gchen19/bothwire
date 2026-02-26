#!/bin/bash
# =============================================================================
# Claude Code Planner — Interactive Planning Phase
# =============================================================================
# Usage: ./scripts/plan.sh <goal> [options]
#
# Uses Claude Code to analyze your codebase and produce a structured plan
# that you review and approve before handing off to the overnight runner.
#
# Workflow:
#   1. ./scripts/plan.sh "Refactor auth to use DI and add tests"
#   2. Review/edit scripts/plans/<name>.json
#   3. ./scripts/run.sh scripts/plans/<name>.json   (overnight)
#
# Options:
#   --name NAME        Plan filename (default: derived from goal)
#   --dir DIR          Plans directory (default: scripts/plans)
#   --max-turns N      Max turns for planning session (default: 30)
#   --tools TOOLS      Allowed tools for planning (default: Read,Bash)
#   --budget USD       Max budget in USD, written into plan (default: 5.00)
#   --edit PLAN        Re-open an existing plan for refinement
#   --validate PLAN    Validate a plan JSON without running it
#
# Examples:
#   ./scripts/plan.sh "Add rate limiting to all API endpoints"
#   ./scripts/plan.sh "Migrate database" --name db-migration --budget 10
#   ./scripts/plan.sh --edit scripts/plans/db-migration.json
#   ./scripts/plan.sh --validate scripts/plans/db-migration.json
# =============================================================================

set -euo pipefail

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------
PLANS_DIR="scripts/plans"
MAX_TURNS=30
ALLOWED_TOOLS="Read,Bash"
PLAN_NAME=""
EDIT_PLAN=""
VALIDATE_PLAN=""
GOAL=""
BUDGET="5.00"

# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------
while [[ $# -gt 0 ]]; do
    case "$1" in
        --name)
            PLAN_NAME="$2"
            shift 2
            ;;
        --dir)
            PLANS_DIR="$2"
            shift 2
            ;;
        --max-turns)
            MAX_TURNS="$2"
            shift 2
            ;;
        --tools)
            ALLOWED_TOOLS="$2"
            shift 2
            ;;
        --budget)
            BUDGET="$2"
            shift 2
            ;;
        --edit)
            EDIT_PLAN="$2"
            shift 2
            ;;
        --validate)
            VALIDATE_PLAN="$2"
            shift 2
            ;;
        --help|-h)
            head -33 "$0" | tail -28
            exit 0
            ;;
        *)
            if [[ -z "$GOAL" ]]; then
                GOAL="$1"
            else
                echo "Error: Unexpected argument '$1'"
                exit 1
            fi
            shift
            ;;
    esac
done

mkdir -p "$PLANS_DIR"

# ---------------------------------------------------------------------------
# Validate mode
# ---------------------------------------------------------------------------
if [[ -n "$VALIDATE_PLAN" ]]; then
    echo "Validating plan: $VALIDATE_PLAN"

    if [[ ! -f "$VALIDATE_PLAN" ]]; then
        echo "ERROR: File not found: $VALIDATE_PLAN"
        exit 1
    fi

    # Validate JSON structure
    if ! PLAN_PATH="$VALIDATE_PLAN" python3 -c "
import json, sys, os

with open(os.environ['PLAN_PATH']) as f:
    plan = json.load(f)

errors = []

if 'goal' not in plan:
    errors.append('Missing top-level \"goal\" field')

if 'tasks' not in plan:
    errors.append('Missing top-level \"tasks\" field')
else:
    task_ids = set()
    for i, task in enumerate(plan['tasks']):
        prefix = f'Task {i}'
        if 'id' not in task:
            errors.append(f'{prefix}: missing \"id\"')
        else:
            prefix = f'Task \"{task[\"id\"]}\"'
            if task['id'] in task_ids:
                errors.append(f'{prefix}: duplicate id')
            task_ids.add(task['id'])

        if 'description' not in task:
            errors.append(f'{prefix}: missing \"description\"')
        if 'verification' not in task:
            errors.append(f'{prefix}: missing \"verification\"')

        # Validate dependency references
        deps = task.get('depends_on') or []
        if isinstance(deps, str):
            deps = [deps]
        for dep in deps:
            if dep not in task_ids:
                # Check if it's defined later (forward ref)
                found = any(t.get('id') == dep for t in plan['tasks'])
                if not found:
                    errors.append(f'{prefix}: depends_on references unknown task \"{dep}\"')

    print(f'Plan: {plan.get(\"goal\", \"(no goal)\")}')
    print(f'   Tasks: {len(plan[\"tasks\"])}')

    if 'max_budget_usd' in plan:
        print(f'   Budget: \${plan[\"max_budget_usd\"]}')

    phases = {}
    for t in plan['tasks']:
        phase = t.get('phase', 'default')
        phases.setdefault(phase, []).append(t['id'])
    if len(phases) > 1 or 'default' not in phases:
        print(f'   Phases: {len(phases)}')
        for p, ids in phases.items():
            print(f'     {p}: {len(ids)} tasks')

if errors:
    print()
    print('Validation errors:')
    for e in errors:
        print(f'   - {e}')
    sys.exit(1)
else:
    print()
    print('Plan is valid')
" 2>&1; then
        exit 1
    fi
    exit 0
fi

# ---------------------------------------------------------------------------
# Edit/refine mode
# ---------------------------------------------------------------------------
if [[ -n "$EDIT_PLAN" ]]; then
    if [[ ! -f "$EDIT_PLAN" ]]; then
        echo "ERROR: File not found: $EDIT_PLAN"
        exit 1
    fi

    echo "Refining existing plan: $EDIT_PLAN"

    EXISTING_PLAN=$(cat "$EDIT_PLAN")

    claude -p "Here is an existing task plan I'd like you to refine:

\`\`\`json
${EXISTING_PLAN}
\`\`\`

Please review this plan in the context of the current codebase. Check that:
1. File paths referenced in tasks actually exist
2. Verification commands are valid for this project
3. Task ordering and dependencies make sense
4. Descriptions are detailed enough for unattended execution
5. No critical steps are missing

Output the refined plan as a COMPLETE JSON file to ${EDIT_PLAN}.
Keep the same structure. Add, remove, or modify tasks as needed.
Explain any changes you made." \
        --allowedTools "${ALLOWED_TOOLS},Edit" \
        --max-turns "${MAX_TURNS}"

    echo ""
    echo "Plan updated: $EDIT_PLAN"
    echo "   Review it, then run: ./scripts/run.sh $EDIT_PLAN"
    exit 0
fi

# ---------------------------------------------------------------------------
# New plan mode
# ---------------------------------------------------------------------------
if [[ -z "$GOAL" ]]; then
    echo "Error: Please provide a goal."
    echo "Usage: ./scripts/plan.sh \"your goal here\""
    echo "       ./scripts/plan.sh --edit existing-plan.json"
    echo "       ./scripts/plan.sh --validate plan.json"
    exit 1
fi

# Derive plan name from goal if not provided
if [[ -z "$PLAN_NAME" ]]; then
    PLAN_NAME=$(echo "$GOAL" | tr '[:upper:]' '[:lower:]' | tr -cs '[:alnum:]' '-' | sed 's/^-//;s/-$//' | cut -c1-50)
fi

PLAN_FILE="${PLANS_DIR}/${PLAN_NAME}.json"

if [[ -f "$PLAN_FILE" ]]; then
    echo "Plan already exists: $PLAN_FILE"
    read -p "   Overwrite? [y/N] " -n 1 -r
    echo
    [[ $REPLY =~ ^[Yy]$ ]] || exit 1
fi

echo "Generating plan for: $GOAL"
echo "   Output: $PLAN_FILE"
echo "   Budget: \$${BUDGET}"
echo ""

BUDGET_VALUE="$BUDGET" PLAN_OUTPUT="$PLAN_FILE" claude -p "Analyze the codebase and create a detailed execution plan for the following goal:

GOAL: ${GOAL}

Instructions:
1. Explore the codebase to understand the current structure, conventions, and test setup.
2. Break the goal down into discrete, sequential tasks that can each be executed independently by an AI coding agent (Claude Code) running unattended.
3. Each task should be self-contained with enough context that the agent doesn't need to ask questions.
4. Order tasks so that dependencies flow forward (earlier tasks complete before later ones start).
5. Include verification steps that can programmatically confirm success (test commands, lint, build, etc).
6. Be specific about file paths, function names, and expected behavior.

Output a JSON file to ${PLAN_FILE} with exactly this structure:

{
  \"goal\": \"<the high-level goal>\",
  \"generated_at\": \"<ISO timestamp>\",
  \"max_budget_usd\": ${BUDGET},
  \"context\": {
    \"key_files\": [\"<important files the agent should know about>\"],
    \"conventions\": \"<coding conventions, test framework, etc>\",
    \"build_command\": \"<how to build>\",
    \"test_command\": \"<how to run tests>\",
    \"lint_command\": \"<how to lint>\"
  },
  \"tasks\": [
    {
      \"id\": \"01-short-slug\",
      \"phase\": \"<optional phase name for grouping parallel tasks>\",
      \"description\": \"<detailed prompt that will be sent to Claude Code verbatim. Include specific file paths, function signatures, expected behavior, and edge cases. This should be 5-15 sentences minimum — the more detail the better since the agent runs unattended.>\",
      \"files\": [\"<files this task will likely touch>\"],
      \"depends_on\": [\"<task id this depends on, or empty array>\"],
      \"verification\": \"<shell command(s) to verify success>\",
      \"estimated_complexity\": \"low|medium|high\",
      \"rollback_hint\": \"<what to revert if this fails>\"
    }
  ]
}

Rules:
- Task IDs must be zero-padded and prefixed: 01-xxx, 02-xxx, etc.
- Tasks within the same phase CAN run in parallel. Different phases run sequentially.
- If no parallelism is possible, omit the phase field or give each task a unique phase.
- descriptions must be thorough. Imagine you are writing instructions for a capable but literal-minded developer who cannot ask clarifying questions.
- Every task MUST have a verification command.
- Prefer many small tasks over few large ones." \
    --allowedTools "${ALLOWED_TOOLS}" \
    --max-turns "${MAX_TURNS}"

# ---------------------------------------------------------------------------
# Post-generation validation
# ---------------------------------------------------------------------------
echo ""
if [[ -f "$PLAN_FILE" ]]; then
    echo "Plan generated: $PLAN_FILE"
    echo ""

    # Quick summary
    PLAN_PATH="$PLAN_FILE" python3 -c "
import json, os
with open(os.environ['PLAN_PATH']) as f:
    plan = json.load(f)
print(f'   Goal: {plan[\"goal\"]}')
print(f'   Tasks: {len(plan[\"tasks\"])}')
if 'max_budget_usd' in plan:
    print(f'   Budget: \${plan[\"max_budget_usd\"]}')
for t in plan['tasks']:
    complexity = t.get('estimated_complexity', '?')
    deps = t.get('depends_on') or []
    dep_str = f' (depends on: {\", \".join(deps)})' if deps else ''
    print(f'     [{complexity:6s}] {t[\"id\"]}{dep_str}')
print()
" 2>/dev/null || echo "   (could not parse plan summary)"

    echo "Next steps:"
    echo "  1. Review and edit: $PLAN_FILE"
    echo "  2. Validate:        ./scripts/plan.sh --validate $PLAN_FILE"
    echo "  3. Refine with AI:  ./scripts/plan.sh --edit $PLAN_FILE"
    echo "  4. Execute:         ./scripts/run.sh $PLAN_FILE"
else
    echo "ERROR: Plan file was not created. Check Claude's output above for errors."
    exit 1
fi
