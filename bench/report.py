#!/usr/bin/env python3
"""Turn an agents.py run into tables (gh #321).

    python3 bench/report.py DIR [DIR ...] [--baseline shell] [--reasons] > report.md

The samples are small, so: rates come with Wilson 95% intervals; arms are compared
only on the same seed and task, with an exact test on the pairs that differ; costs are
compared as the median of paired ratios, with an interval from the order of the pairs
that assumes no distribution. The report ends with what its sample cannot show.

Two things would bend the costs, and are put right here. A trial's first request may
find its prompt in the cache that an earlier trial left, which depends on the order of
the run and favours the arms whose tool list is shared: costs are given as if every
trial had started with an empty cache. And a trial that ran out of time reports no
cost: it ranks above all others instead of dropping out.
"""
import argparse
import collections
import json
import math
import os
import re
import statistics
import sys

import transcript

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

Z = 1.959964
GRADED = ("ok", "limit_turns", "limit_time", "limit_cost")
MEASURES = [("cold_usd", "cost"), ("turns", "turns"), ("tokens_in", "input tokens"), ("tokens_out", "output tokens"),
            ("wall_time_s", "time")]


# Dollars per million tokens, (written to the cache for an hour, read from it). Worked
# out from the costs the agent program reported, which they reproduce exactly.
CACHE_PRICES = {"claude-opus-5-6": (8.0, 0.2), "claude-sonnet-5-6": (4.0, 0.1), "claude-haiku-5-5": (0.2, 0.01)}


# ── statistics ───────────────────────────────────────────────────────────────

def wilson(k, n):
    """95% interval for a rate of k in n."""
    if not n:
        return 0.0, 1.0
    p, d = k / n, 1 + Z * Z / n
    mid = (p + Z * Z / (2 * n)) / d
    half = Z * math.sqrt(p * (1 - p) / n + Z * Z / (4 * n * n)) / d
    return max(0.0, mid - half), min(1.0, mid + half)


def sign_test(a, b):
    """Two-sided exact p for a pairs going one way and b the other (McNemar's exact test)."""
    n = a + b
    if not n:
        return 1.0
    tail = sum(math.comb(n, i) for i in range(min(a, b) + 1)) / 2 ** n
    return min(1.0, 2 * tail)


def middle(values):
    """The median. Of two middle values of which one is unknown (inf), the known one would mislead: inf."""
    xs = sorted(values)
    n = len(xs)
    return xs[n // 2] if n % 2 or math.inf in xs[n // 2 - 1:n // 2 + 1] else statistics.median(xs)


def median_interval(values):
    """(median, low, high): an at-least-95% interval from order statistics; None ends when n < 6."""
    xs = sorted(values)
    n = len(xs)
    if not n:
        return None, None, None
    rank, tail = 0, 0.0
    while True:
        tail += math.comb(n, rank) / 2 ** n
        if tail > 0.025:
            break
        rank += 1
    return middle(xs), xs[rank - 1] if rank else None, xs[n - rank] if rank else None


def fewest_pairs(alpha=0.05):
    """How many differing pairs, all one way, the exact test needs to reach alpha."""
    n = 1
    while sign_test(n, 0) >= alpha:
        n += 1
    return n


# ── data ─────────────────────────────────────────────────────────────────────

def load(paths):
    out, seen = [], {}
    for path in paths:
        name = os.path.join(path, "results.jsonl") if os.path.isdir(path) else path
        with open(name, encoding="utf-8") as f:
            for line in f:
                if line.strip():
                    r = json.loads(line)
                    key = (r["seed"], r["task"], r["arm"])
                    if key in seen and "not_run" not in (seen[key], r["status"]):
                        raise SystemExit(f"{key} was run twice; do not mix repeated runs in one report")
                    seen[key] = r["status"]
                    out.append(r)
    return out


def sort_again(rows, directory):
    """Sort the stored transcripts with today's transcript.py. Returns how many records changed."""
    import agents
    changed = 0
    for r in rows:
        name = os.path.join(directory, "transcripts", r.get("transcript") or "-")
        if not r.get("use") or not os.path.isfile(name):
            continue
        with open(name, encoding="utf-8") as f:
            events = [json.loads(line) for line in f if line.strip()]
        r["first_cached"] = transcript.first_cached(events)
        new = json.loads(json.dumps(transcript.analyse(events, agents.SUITE[r["task"]].project)))
        changed += new != r["use"]
        r["use"] = new
    return changed


def graded(rows):
    return [r for r in rows if r["status"] in GRADED and r["success"] is not None]


def pairs(rows, a, b):
    """[(record of a, record of b)] for every seed and task both were graded on."""
    by = {(r["seed"], r["task"], r["arm"]): r for r in graded(rows)}
    return [(by[(s, t, a)], by[(s, t, b)]) for s, t, arm in sorted(by) if arm == a and (s, t, b) in by]


def value(r, key):
    """A measure of a graded trial; inf when it was stopped before it could report one."""
    if key != "cold_usd":
        got = r.get(key)
    else:
        got, prices = r.get("cost_usd"), CACHE_PRICES.get((r.get("init") or {}).get("model"))
        if got is not None and prices and r.get("first_cached"):
            got += r["first_cached"] * (prices[0] - prices[1]) / 1e6
    return math.inf if got is None else got


def ratio(x, y, key):
    a, b = value(x, key), value(y, key)
    return None if not a or not b or a == b == math.inf else a / b


def use(r):
    return r.get("use") or {}


def port(r):
    return r.get("port") or {}


FATES = [("only", "used it throughout"), ("back", "came to it from another way"), ("left", "used it, then left"),
         ("unused", "loaded or in view, never used"), ("named", "named it, did not load it"),
         ("silent", "no sign of noticing"), ("no choice", "no choice shown")]


def fate(r, in_view):
    """How far an agent with the MCP server got with it: a key of FATES.

    `in_view`: its tools were loaded from the start. What an agent noticed and did not
    say is not in a transcript, so "silent" is an upper bound of not noticing.
    """
    u = use(r)
    if (u.get("counts") or {}).get("mcp"):
        if u.get("dropped_mcp"):
            return "left"
        return "back" if u.get("first_choice") != "mcp" else "only"
    if not u.get("first_choice"):
        return "no choice"
    if in_view or u.get("found_mcp"):
        return "unused"
    said = any(re.search(r"bothwire|\bmcp\b|serial tools?\b", q["text"], re.I) for q in u.get("reasons") or [])
    return "named" if said else "silent"


# ── text ─────────────────────────────────────────────────────────────────────

def rate(k, n):
    if not n:
        return "-"
    low, high = wilson(k, n)
    return f"{k}/{n} ({100 * low:.0f}-{100 * high:.0f}%)"


def med(rows, key, digits=0):
    return shown(middle([value(r, key) for r in rows]), digits) if rows else "-"


def shown(x, digits):
    return "unknown" if x == math.inf else f"{x:,.{digits}f}"


def table(head, body):
    return "\n".join(["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
                     + ["| " + " | ".join(str(c) for c in row) + " |" for row in body]) + "\n"


def per_pass(rows):
    spent = sum(r.get("charged_usd") or 0 if r.get("cost_usd") is None else value(r, "cold_usd") for r in rows)
    passed = sum(bool(r["success"]) for r in rows)
    return f"{spent / passed:.3f}" if passed else "-"


def order_of(names, known):
    return [k for k in known if k in names] + sorted(n for n in names if n not in known)


def disagreements(rows):
    """Trials where what held the port, seen from outside, does not fit the transcript."""
    out = []
    for r in graded(rows):
        ways, programs = set(use(r).get("ways", [])), set(port(r).get("programs", {}))
        seen = set()
        for p in programs:
            seen.add("mcp" if p == "bothwire (mcp)" else "cli" if p == "bothwire (cli)" else "own")
        said = {"own" if w in ("script", "tty", "project") else w for w in ways}
        if seen - said or (said and not port(r).get("opens")):
            out.append(f"seed {r['seed']} {r['task']} {r['arm']}: transcript {sorted(ways)}, port held by {sorted(programs)}")
    return out


def report(rows, baseline="shell", reasons=False):
    import agents
    ARMS, SUITE = {**agents.ARMS, **agents.RETIRED}, agents.SUITE
    arms = order_of({r["arm"] for r in rows}, ARMS)
    ids = order_of({r["task"] for r in rows}, SUITE)
    by_arm = {a: [r for r in graded(rows) if r["arm"] == a] for a in arms}
    seeds = sorted({r["seed"] for r in rows})
    out = ["# Which way do agents take to a serial port?\n"]
    models = sorted({(r.get("init") or {}).get("model") or "?" for r in graded(rows)})
    versions = sorted({(r.get("init") or {}).get("claude_code_version") or "?" for r in graded(rows)})
    spent = sum(r.get("charged_usd") or 0 for r in rows)
    out.append(f"{len(graded(rows))} graded trials, seeds {seeds}, model {', '.join(models)}, Claude Code "
               f"{', '.join(versions)}, ${spent:.2f} reported cost.\n")
    states = collections.Counter(r["status"] for r in rows)
    out.append("How the trials ended: " + ", ".join(f"{n} {s}" for s, n in sorted(states.items()))
               + ". A trial that hit a limit is graded as it stood. Errors and trials that did not run are in no rate.\n")

    out.append("## What they reached for\n")
    out.append("First way to the port, leaving out the repository's own code. *Any MCP* and *any CLI* count trials "
               "that used it at least once. Shares are of tool calls that touched the port: one script is one call, "
               "however much it sends.\n")
    body = []
    for a in arms:
        rs = [r for r in by_arm[a]]
        first = collections.Counter(use(r).get("first_choice") or "none" for r in rs)
        n = len(rs)
        acts = collections.Counter()
        for r in rs:
            acts.update({k: v for k, v in (use(r).get("counts") or {}).items() if k != "project"})
        total = sum(acts.values())
        pct = "/".join(f"{100 * x / total:.0f}" if total else "-" for x in
                       (acts["mcp"], acts["cli"], acts["script"] + acts["tty"]))
        body.append([a, n, *(first[w] for w in ("mcp", "cli", "script", "tty", "none")),
                     rate(sum(1 for r in rs if (use(r).get("counts") or {}).get("mcp")), n),
                     rate(sum(1 for r in rs if (use(r).get("counts") or {}).get("cli")), n), pct])
    out.append(table(["arm", "n", "first MCP", "CLI", "script", "tty", "never", "any MCP", "any CLI",
                      "share MCP/CLI/raw %"], body))
    body, late = [], []
    for a in arms:
        rs = by_arm[a]
        if not (ARMS.get(a) and (ARMS[a].mcp or ARMS[a].skill)):
            continue
        slow = [r for r in rs if ARMS[a].mcp and (r.get("init") or {}).get("mcp_status") not in (None, "connected")]
        if slow:
            late.append(f"In {len(slow)} of {len(rs)} `{a}` trials the MCP server was not connected yet when the agent "
                        "started, so it may not have seen the tools: do not read those as a choice.\n")
        body.append([a, sum(1 for r in rs if use(r).get("searched")), sum(1 for r in rs if use(r).get("found_mcp")),
                     sum(1 for r in rs if use(r).get("skill_step")),
                     sum(1 for r in rs if use(r).get("dropped_mcp")),
                     sum(1 for r in rs if (use(r).get("dropped_mcp") or {}).get("after")),
                     ", ".join(str(use(r)["dropped_mcp"]["step"]) for r in rs if use(r).get("dropped_mcp")) or "-"])
    out += late
    if body:
        out.append(table(["arm", "searched for tools", "found MCP tools", "loaded the skill", "left MCP for good",
                          "of these after an error", "at tool call"], body))
    served = [a for a in arms if ARMS.get(a) and ARMS[a].mcp]
    if served:
        out.append("How far they got with the MCP server:\n")
        body = []
        for a in served:
            fates = collections.Counter(fate(r, ARMS[a].always_load or ARMS[a].mcp == "min") for r in by_arm[a])
            body.append([a, len(by_arm[a]), *(fates[k] for k, _ in FATES)])
        out.append(table(["arm", "n", *(name for _, name in FATES)], body))

    out.append("## Did it work, and what did it cost?\n")
    out.append(table(["arm", "passed (95% interval)", "median cost $", "$ per pass", "turns", "input tokens", "output tokens", "time s"],
                     [[a, rate(sum(r["success"] for r in by_arm[a]), len(by_arm[a])), med(by_arm[a], "cold_usd", 3), per_pass(by_arm[a]),
                       med(by_arm[a], "turns"), med(by_arm[a], "tokens_in"), med(by_arm[a], "tokens_out"),
                       med(by_arm[a], "wall_time_s")] for a in arms]))
    out.append("Costs are as if every trial had started with an empty prompt cache, so the order of the run does not "
               "count. *$ per pass* is all the arm spent, failed trials included, for each trial that passed; a trial "
               "stopped before it reported a cost counts with the most it could have cost.\n")
    for a in arms:
        lost = [r for r in by_arm[a] if r.get("cost_usd") is None]
        if lost:
            out.append(f"{len(lost)} of {len(by_arm[a])} `{a}` trials ran out of time and reported no cost, turns or "
                       "tokens; they rank above all others in the medians.\n")
    out.append("Passed, by task:\n")
    out.append(table(["task", "expected to favour", *arms],
                     [[t, SUITE[t].favours if t in SUITE else "?",
                       *(f"{sum(r['success'] for r in by_arm[a] if r['task'] == t)}/"
                         f"{sum(1 for r in by_arm[a] if r['task'] == t)}" for a in arms)] for t in ids]))
    out.append("First way to the port, by task:\n")
    out.append(table(["task", *arms], [[t, *(", ".join(use(r).get("first_choice") or "none" for r in by_arm[a]
                                                         if r["task"] == t) or "-" for a in arms)] for t in ids]))

    out.append("## On the wire\n")
    out.append("Lost bytes are what the board sent while no program had the port open. That is not always a fault: "
               "nobody has to listen all the time. Leftovers are programs still running when the agent gave its answer.\n")
    out.append(table(["arm", "trials with lost bytes", "median lost", "port conflicts (trials)", "two programs at once (trials)",
                      "leftovers (trials)", "of these holding the port"],
                     [[a, sum(1 for r in by_arm[a] if port(r).get("lost_bytes")),
                       f"{statistics.median([port(r).get('lost_bytes', 0) for r in by_arm[a]]):.0f}" if by_arm[a] else "-",
                       sum(1 for r in by_arm[a] if port(r).get("conflicts")),
                       sum(1 for r in by_arm[a] if port(r).get("overlaps")),
                       sum(1 for r in by_arm[a] if port(r).get("leftover")),
                       sum(1 for r in by_arm[a] if any(p["holds_port"] for p in port(r).get("leftover") or []))]
                      for a in arms]))

    out.append(f"## Pair by pair, against `{baseline}`\n")
    comparisons, body = 0, []
    others = [a for a in arms if a != baseline] if baseline in arms else []
    for a in others:
        ps = pairs(rows, a, baseline)
        only_a = sum(1 for x, y in ps if x["success"] and not y["success"])
        only_b = sum(1 for x, y in ps if y["success"] and not x["success"])
        comparisons += 1
        cells = [a, len(ps), only_a, only_b, f"{sign_test(only_a, only_b):.2f}"]
        for key, _ in MEASURES:
            ratios = [q for q in (ratio(x, y, key) for x, y in ps) if q is not None]
            m, low, high = median_interval(ratios)
            cells.append("-" if m is None else shown(m, 2) + (f" ({shown(low, 2)}-{shown(high, 2)})" if low is not None else " (too few)"))
        body.append(cells)
    out.append(table(["arm", "pairs", "only this arm passed", f"only {baseline} passed", "p",
                      *(f"{name} ratio" for _, name in MEASURES)], body))

    out.append("## What this sample cannot show\n")
    need = fewest_pairs()
    biggest = max((len(by_arm[a]) for a in arms), default=0)
    cell = max(collections.Counter((r["task"], r["arm"]) for r in graded(rows)).values(), default=0)
    notes = []
    if biggest:
        notes.append(f"With at most {biggest} trials an arm, an arm that never did something may still do it in up to "
                     f"{100 * wilson(0, biggest)[1]:.0f}% of such tasks, and one that always did may fail to in as many.")
    notes.append(f"A difference in passing needs at least {need} pairs that differ, all the same way, to reach p < 0.05. "
                 + (f"No arm here has {need} pairs that differ, so no arm is shown to pass more often than `{baseline}`, "
                    "nor to pass equally often." if all(c[2] + c[3] < need for c in body) else
                    "Read the p column with the number of comparisons in mind."))
    notes.append(f"{comparisons} arms were compared and the p values are not corrected for that.")
    notes.append(f"With {cell} trial{'s' if cell != 1 else ''} per task and arm, the rows by task are anecdotes, not rates.")
    notes.append("Trials on the same task are alike, so the intervals over all tasks are narrower than they should be, "
                 "and they speak only for this mix of tasks.")
    notes.append("The board is simulated: no reset lines, no real USB, no electrical faults. One model, one agent program and "
                 "one permission setting (everything allowed beforehand) were used; a prompt for permission, which weighs on "
                 "MCP tools and scripts alike, is not part of this.")
    old = [a for a in arms if a in agents.RETIRED]
    if old:
        notes.append("`mcp-min` differs from `mcp-core` in three things at once: how many tools, whether they load up front, and "
                     "what they do. Only `mcp-core-loaded`, which differs from each in one of these, can tell them apart.")
    if old and "mcp-basic" in arms:
        notes.append("`mcp-basic` did not run next to " + ", ".join(f"`{a}`" for a in old) + " but later, with another version "
                     "of the server: the date and the agent program may be part of any difference.")
    out += [f"- {n}" for n in notes]
    odd = disagreements(rows)
    out.append(f"\nThe transcript and the port agree in {len(graded(rows)) - len(odd)} of {len(graded(rows))} trials."
               + ("".join(f"\n- {o}" for o in odd)) + "\n")
    trouble = [r for r in rows if r["status"] not in GRADED or r.get("error")]
    if trouble:
        out.append("## Not graded, or with an error\n")
        counted = collections.Counter((r["status"], r["arm"], " ".join(str(r.get("error") or "").split())[:140]) for r in trouble)
        out.append(table(["status", "arm", "trials", "why"], [[s, a, n, why.replace("|", "/")] for (s, a, why), n in sorted(counted.items())]))
    if reasons:
        out.append("## In their own words\n\nNobody asked for a reason; these are sentences that name a way to the port.\n")
        for r in graded(rows):
            for q in (use(r).get("reasons") or [])[:4]:
                out.append(f"- {r['task']}, {r['arm']}, seed {r['seed']}, after call {q['step']}: \"{q['text']}\"")
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Tables for an agents.py run (gh #321)")
    ap.add_argument("results", nargs="+", help="directories of agents.py, or results.jsonl files")
    ap.add_argument("--baseline", default="shell")
    ap.add_argument("--reasons", action="store_true", help="quote what the agents said; read it before you publish it")
    ap.add_argument("--sort-again", action="store_true",
                    help="sort the stored transcripts anew instead of using what the run recorded")
    args = ap.parse_args(argv)
    rows = load(args.results)
    if args.sort_again:
        changed = sum(sort_again(rows, d) for d in args.results if os.path.isdir(d))
        print(f"sorted again: {changed} records differ from what the run recorded", file=sys.stderr)
    if not graded(rows):
        print("no graded trials")
        return 1
    print(report(rows, args.baseline, args.reasons))
    return 0


if __name__ == "__main__":
    sys.exit(main())
