"""Reference solver through `bothwire-mcp` (gh #363).

The same playbook as the other two reference solvers, over a link that goes
through the MCP tools an agent uses, called as a client calls them: JSON-RPC
over stdio.

  open      serial_open
  write     serial_send, hex
  read      serial_read from the last answer's next_cursor
  set_baud  serial_open at the new rate, on the open session
  break     send_break
  close     serial_close

`serial_send` and `send_break` need the `full` tools.

A failure here is a bug in the MCP or in this file: reference-cli passes the
same tasks through the same sessions.

Everything Bothwire writes goes to a private temp dir, so the trial neither sees
nor touches a Bothwire that is already running. `bothwire-mcp` is looked for beside
the `bothwire` that `--bothwire` or PATH names; without both, every trial reports
`skipped`.
"""
import json
import os
import shutil
import subprocess
import tempfile
import time

from . import Solver, SolverSkipped
from . import playbook
from .reference_cli import find_bothwire
from .shell import Shell


class McpError(RuntimeError):
    pass


class Mcp:
    """A `bothwire-mcp` child process and its JSON-RPC stdio."""

    def __init__(self, bothwire, workdir):
        env = dict(os.environ, HOME=workdir, BOTHWIRE_BIN=bothwire, BOTHWIRE_SOCKET_DIR=workdir,
                   BOTHWIRE_MCP_REGISTRY=os.path.join(workdir, "registry.json"),
                   BOTHWIRE_MCP_APP_SOCKET=os.path.join(workdir, "no-app.sock"), BOTHWIRE_MCP_TOOLS="full")
        for name in ("CONFIG", "DATA", "CACHE", "STATE"):
            env[f"XDG_{name}_HOME"] = os.path.join(workdir, name.lower())
        env.pop("BOTHWIRE_CONFIG_DIR", None)      # beats HOME and XDG_CONFIG_HOME
        self.proc = subprocess.Popen([mcp_beside(bothwire)], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                     env=env, text=True)
        self.calls = 0
        self.last_id = 0
        self.request("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                    "clientInfo": {"name": "bench", "version": "0"}})
        self.send({"method": "notifications/initialized"})

    def send(self, msg):
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params):
        self.last_id += 1
        self.send({"id": self.last_id, "method": method, "params": params})
        for line in self.proc.stdout:
            resp = json.loads(line)
            if resp.get("id") == self.last_id:
                if "error" in resp:
                    raise McpError(f"{method}: {resp['error']}")
                return resp["result"]
        raise McpError(f"{method}: bothwire-mcp exited")

    def call(self, tool, **args):
        self.calls += 1
        result = self.request("tools/call", {"name": tool, "arguments": args})
        answer = json.loads(result["content"][0]["text"])
        if not answer.get("ok"):
            raise McpError(f"{tool}: {answer.get('error')}")
        return answer

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()


def mcp_beside(bothwire):
    head, tail = os.path.split(bothwire)
    return os.path.join(head, tail.replace("bothwire", "bothwire-mcp", 1))


class McpLink:
    def __init__(self, mcp, port, baud):
        self.mcp = mcp
        self.port = port
        self.session = None
        self.open(baud or 115200)

    def open(self, baud):
        self.session = self.mcp.call("serial_open", port=self.port, baud=baud)["session_id"]
        self.cursor = 0

    def write(self, data):
        if data:
            self.mcp.call("serial_send", session_id=self.session, hex=True,
                          data=" ".join(f"{b:02X}" for b in data))

    def read(self, timeout):
        deadline = time.monotonic() + max(timeout, 0.0)
        while True:
            got = self.mcp.call("serial_read", session_id=self.session, cursor=self.cursor)
            if got.get("bytes_lost"):
                raise McpError(f"{got['bytes_lost']} bytes lost")
            self.cursor = got["next_cursor"]
            # Hex only when the text isn't the bytes.
            data = bytes.fromhex(got["data_hex"]) if "data_hex" in got else got["buffer"].encode()
            if data or time.monotonic() >= deadline:
                return data
            time.sleep(min(0.05, max(0.0, deadline - time.monotonic())))

    def set_baud(self, rate):
        got = self.mcp.call("serial_open", port=self.port, baud=rate)
        if got["session_id"] != self.session or got["baud"] != rate:
            raise McpError(f"asked for {rate} baud, got {got}")

    def send_break(self):
        self.mcp.call("send_break", session_id=self.session)

    def close(self):
        if self.session:
            session, self.session = self.session, None
            self.mcp.call("serial_close", session_id=session)


class ReferenceMcp(Solver):
    name = "reference-mcp"
    arm = "reference"

    def available(self):
        bothwire = find_bothwire(self.options.get("bothwire"))
        if bothwire and find_bothwire(mcp_beside(bothwire)):
            return True, ""
        return False, "no bothwire with bothwire-mcp beside it on PATH (pass --bothwire PATH)"

    def solve(self, task, ports, baud, prompt_text):
        ok, reason = self.available()
        if not ok:
            raise SolverSkipped(reason)
        workdir = tempfile.mkdtemp(prefix="bnm.", dir="/tmp")
        mcp, links, shells = None, [], []
        try:
            mcp = Mcp(find_bothwire(self.options.get("bothwire")), workdir)
            for i, (port, rate) in enumerate(zip(ports, baud)):
                links.append(McpLink(mcp, port, rate))
                shells.append(Shell(links[-1], name=f"port{i}"))
            return playbook.solve(task, shells)
        finally:
            self.meta["retries"] = sum(s.retries for s in shells)
            self.meta["notes"] = {"commands": sum(s.commands for s in shells)}
            for link in links:
                try:
                    link.close()
                except (McpError, OSError, ValueError):
                    pass
            if mcp:
                self.meta["tool_calls"] = mcp.calls
                mcp.close()
            shutil.rmtree(workdir, ignore_errors=True)
