"""Solver interface for the benchmark (gh #320), and the registry run.py uses.

A solver gets one trial and returns the JSON answer the task asks for:

    solver.solve(task, ports, baud, prompt_text) -> dict

  task         tasks.TaskView: id, params (e.g. the flash blob), answer_format,
               answer_example, budget_s. Reference solvers use it; an agent arm
               should use prompt_text only, so it knows what a user would know.
  ports        list of port paths (two for two-ports).
  baud         list of baud rates aligned with ports; None where the task does
               not tell it (find-baud).
  prompt_text  the exact natural-language prompt. Both agent arms get these
               same words (#321).

After solve() returns (or raises), `solver.meta` holds what the results line
records; anything a solver cannot measure stays None:

    tool_calls, tokens_in, tokens_out, cost_usd, retries, notes

Raise SolverSkipped when the solver cannot run here (no `bothwire` binary, no
API key): the trial is recorded as skipped, not failed.

#321 plugs agents in the same way, e.g. `run.py --solver agents:ArmA`
(`module:Class`, imported from bench/ or the current directory). An agent
solver runs `claude -p "<prompt_text>"` in a clean working dir, fills meta from
the stream-json output, and returns `tasks.parse_answer(final_text)`.
"""
import importlib


class SolverSkipped(Exception):
    """This solver cannot run in this environment; the trial is not graded."""


class Solver:
    name = "base"
    arm = "reference"      # "reference", or an agent arm label such as "A-mcp", "B-scripts"

    def __init__(self, **options):
        self.options = options
        self.meta = self.empty_meta()

    @staticmethod
    def empty_meta():
        return {"tool_calls": None, "tokens_in": None, "tokens_out": None,
                "cost_usd": None, "retries": 0, "notes": None}

    def available(self):
        """(ok, reason). run.py skips every trial up front when not ok."""
        return True, ""

    def begin(self):
        self.meta = self.empty_meta()

    def solve(self, task, ports, baud, prompt_text):
        raise NotImplementedError


ALIASES = {
    "reference-raw": "reference_raw:ReferenceRaw",
    # #320's acceptance names a pyserial reference; pyserial is not available to
    # the harness (stdlib only), and reference-raw is that solver on termios.
    "reference-pyserial": "reference_raw:ReferenceRaw",
    "reference-cli": "reference_cli:ReferenceCli",
    "reference-mcp": "reference_mcp:ReferenceMcp",
}


def load(spec, **options):
    """A solver instance from a registry name or `module:Class`."""
    target = ALIASES.get(spec, spec)
    if ":" not in target:
        raise ValueError(f"unknown solver {spec!r}; known: {sorted(ALIASES)} or module:Class")
    mod_name, cls_name = target.split(":", 1)
    try:
        mod = importlib.import_module(f"solvers.{mod_name}")
    except ModuleNotFoundError as exc:
        if exc.name not in (f"solvers.{mod_name}",):
            raise
        mod = importlib.import_module(mod_name)
    cls = getattr(mod, cls_name)
    solver = cls(**options)
    if spec in ALIASES:
        solver.name = spec
    return solver
