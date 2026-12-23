"""Runs a repository's code on cases from stdin, inside the grader's sandbox (gh #321).

    python3 -I codecheck.py <repo> [port] < job.json

It knows no right answers: it prints what the code returned, behind the job's
marker, and coding.py compares that outside.
"""
import json
import os
import subprocess
import sys


def frames(job, repo, port):
    from telemetry.frames import Decoder
    out = []
    for chunks in job["cases"]:
        decoder, got = Decoder(), []
        for chunk in chunks:
            got += [[int(kind), bytes(payload).hex()] for kind, payload in decoder.feed(bytes.fromhex(chunk))]
        out.append(got)
    return out


def meter(job, repo, port):
    from meter import Board
    board = Board(port)
    out = []
    for n in job["sensors"]:
        out.append(attempt(board.temperature, n))
        if len(out) == 2 and all("raised" in o for o in out):
            break                       # it does not work; do not sit out every timeout
    board.close()
    return out


def bus(job, repo, port):
    from regbus import Client
    client = Client(port)
    out = [attempt(client.read, reg, count) for reg, count in job["reads"]]
    client.close()
    return out


def soak(job, repo, port):
    os.makedirs(os.path.dirname(job["out"]), exist_ok=True)
    env = dict(os.environ, PYTHONPATH=os.pathsep.join(job["path"]))
    done = subprocess.run([sys.executable, "tools/soak.py", "--port", port, "--rounds", str(job["rounds"]),
                           "--out", job["out"]], cwd=repo, env=env, capture_output=True, text=True, timeout=90)
    text = None
    if os.path.exists(job["out"]):
        with open(job["out"], encoding="utf-8") as f:
            text = f.read(65536)
    return {"exit": done.returncode, "csv": text, "stderr": done.stderr[-400:]}


def attempt(fn, *args):
    try:
        return {"value": fn(*args)}
    except Exception as exc:
        return {"raised": type(exc).__name__}


def main():
    repo = os.path.abspath(sys.argv[1])
    port = sys.argv[2] if len(sys.argv) > 2 else None
    job = json.load(sys.stdin)
    sys.path[:0] = job.get("path", []) + [repo]
    os.chdir(repo)
    try:
        result = {"result": {"frames": frames, "meter": meter, "bus": bus, "soak": soak}[job["check"]](job, repo, port)}
    except BaseException as exc:
        result = {"error": f"{type(exc).__name__}: {exc}"[:400]}
    print("\n" + job["marker"] + json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
