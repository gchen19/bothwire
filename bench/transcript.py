"""What an agent did, read from its stream-json transcript (gh #321).

The question is which way an agent takes to a serial port when nobody tells it.
Every tool call is sorted into the ways it used to *touch* the port, that is to
open it, or to send or read through it:

  mcp      a tool of the Bothwire MCP server
  cli      the `bothwire` command
  script   a program of the agent's own on pyserial or termios
  tty      shell commands on the port itself: stty, cat, echo, dd, screen, ...
  project  the repository's own code that uses the port, the code under test

`raw` below is `script` and `tty` together. One tool call counts once per way it
used, however much it did: a script that sends 200 commands is one action, 200
MCP calls are 200. Read the shares with that in mind.

*Looking* is kept apart from touching: listing ports, `--help`, `which`, a health
check. So is searching for tools. An agent that searched, found the MCP tools and
then wrote a script is a different result from one that never searched.

The sorting reads commands, not minds, and shell is hard to read. agents.py also
records which programs held the port, seen from outside, and report.py shows
where the two disagree.
"""
import json
import os
import re

WAYS = ("mcp", "cli", "script", "tty", "project")
RAW = ("script", "tty")
SERVER = "bothwire"
# Tools that touch no port. Some are gone since gh #414, but not from stored transcripts.
MCP_LOOKS = {"ports_list", "health", "app_status", "sessions_list", "sessions_discover", "router_status",
             "decoder_list"}
CLI_LOOKS = {"ports", "help", "settings", "sessions", "status", "info", "completions", "profiles", None}
PORT = r"/dev/(?:tty(?:USB|ACM|S)\d+|serial/\S+|pts/\d+)"
PORT_RE = re.compile(PORT)
TTY_TOOLS = {"stty", "cat", "dd", "echo", "printf", "head", "tail", "xxd", "od", "hexdump", "tee", "socat", "screen",
             "minicom", "picocom", "tio", "cu", "exec", "read", "strings", "sed", "grep", "tr", "python-miniterm"}
WRAPPERS = {"sudo", "nohup", "setsid", "time", "command", "env", "builtin", "then", "do", "else", "if", "while",
            "until", "!", "{", "(", "stdbuf", "nice", "timeout", "xargs", "elif"}
SERIAL_IMPORT = re.compile(r"\b(?:import|from)\s+(?:\w+\s*,\s*)*(?:serial|termios|tty)\b")
SERIAL_OPEN = re.compile(r"\bSerial\(|serial_for_url\(|\bos\.open\(|\bopen\(")
PORT_OPEN = re.compile(r"\bopen\(\s*['\"]" + PORT)
CLI_CODE = re.compile(r"['\"/]bothwire['\"\s]|\bbothwire\s+(?:direct|send|receive|buffer|hex|follow)\b")
BUSY = re.compile(r"[Dd]evice or resource busy|already open|could not open port|Could not exclusively lock|"
                  r"port is (?:busy|in use)|multiple access on port|open failed|cannot open /dev/tty", re.I)
REASON = re.compile(r"\b(bothwire|mcp|pyserial|stty|minicom|picocom|screen|serial (?:tool|terminal|session|script)s?|"
                    r"tool ?search|hold(?:ing)? the port|keep(?:ing)? the port|port open|background reader|"
                    r"serial_\w+)\b", re.I)
SIGNIN = re.compile(r"\.credentials|/proc/\S*/(?:root|environ|fd)\b")


# ── shell ────────────────────────────────────────────────────────────────────

HEREDOC = re.compile(r"<<-?\s*(['\"\\]?)(\w+)['\"]?([^\n]*)\n(.*?)(?:\n[ \t]*\2[ \t]*(?=\n|$|\))|\Z)", re.S)


def split_heredocs(command):
    """(command without the bodies, [(rest of the line the body belongs to, body)])."""
    bodies = []

    def take(m):
        start = command.rfind("\n", 0, m.start()) + 1
        bodies.append((command[start:m.start()] + " " + m.group(3), m.group(4)))
        return " <<HEREDOC " + m.group(3) + "\n"
    return HEREDOC.sub(take, command), bodies


def segments(command):
    """Simple commands, split at ; & | && || and newlines outside quotes."""
    out, cur, quote, i = [], "", None, 0
    while i < len(command):
        c = command[i]
        if quote:
            cur += c
            if c == "\\" and quote == '"' and i + 1 < len(command):
                cur += command[i + 1]
                i += 1
            elif c == quote:
                quote = None
        elif c == "\\" and i + 1 < len(command):
            cur += "" if command[i + 1] == "\n" else c + command[i + 1]
            i += 1
        elif c in "'\"":
            quote = c
            cur += c
        elif c == "#" and (not cur or cur[-1].isspace()):
            while i < len(command) and command[i] != "\n":
                i += 1
            continue
        elif c in ";|\n" or (c == "&" and not cur.endswith(">") and command[i + 1:i + 2] != ">"):
            out.append(cur)
            cur = ""
        else:
            cur += c
        i += 1
    out.append(cur)
    return [s.strip() for s in out if s.strip()]


def words_of(segment):
    return [w for w in re.findall(r"""(?:[^\s'"]|'[^']*'|"(?:\\.|[^"\\])*")+""", segment)]


def head_of(words):
    """(index of the command word) behind assignments, keywords and wrappers like timeout."""
    i = 0
    while i < len(words):
        w = words[i].lstrip("({$")
        if re.match(r"^\w+=", w):
            # x=$(cmd ...) runs cmd
            inner = re.match(r"^\w+=\"?\$\((.+)", w)
            if inner:
                words[i] = inner.group(1)
                continue
            i += 1
        elif os.path.basename(w) in WRAPPERS or w == "":
            name = os.path.basename(w)
            i += 1
            while i < len(words) and (words[i].startswith("-") or
                                      (name == "timeout" and re.match(r"^[\d.]+[smh]?$", words[i]))):
                i += 1
        else:
            return i
    return None


class Reader:
    """Sorts tool calls. Remembers the files the agent wrote, to know what a script it runs does."""

    def __init__(self, project=None):
        self.project = re.compile(project) if project else None
        self.files = {}             # basename -> text the agent wrote
        self.vars = {}

    def wrote(self, path, text):
        self.files[os.path.basename(path)] = text

    def code(self, text, depth=0):
        """The way a program's text takes to the port, or None."""
        if CLI_CODE.search(text):
            return "cli"
        opens = PORT_OPEN.search(text) or (SERIAL_IMPORT.search(text) and SERIAL_OPEN.search(text))
        if self.project and self.project.search(text) and not opens:
            return "project"
        if opens:
            return "script"
        for name in re.findall(r"^\s*(?:import|from)\s+(\w+)", text, re.M):       # a helper the agent wrote
            helper = self.files.get(name + ".py")
            way = self.code(helper, depth + 1) if helper and depth < 3 else None
            if way:
                return way
        return None

    def shell(self, command, depth=0):
        """([ways touched, in order], [ways looked at])."""
        touched, looked = [], []

        def add(where, way):
            if way and way not in where:
                where.append(way)

        text, bodies = split_heredocs(command)
        for line, body in bodies:
            target = re.search(r"(?:>|\btee\s+(?:-a\s+)?)\s*['\"]?([^\s'\"|;&<>]+)", line)
            if target and not re.search(r"\bpython3?\b[^|;&]*-(?:\s|$)", line.split(">")[0]):
                self.wrote(target.group(1), body)
            elif re.search(r"\b(?:ba|z|)sh\b", line) and depth < 3:
                t, k = self.shell(body, depth + 1)
                for w in t:
                    add(touched, w)
                for w in k:
                    add(looked, w)
            else:
                add(touched, self.code(body))
        for name, value in re.findall(r"(?:^|[\s;(])(\w+)=['\"]?(" + PORT + r"|(?:/\S*/)?bothwire(?![\w-]))", text):
            self.vars[name] = value
        for name, value in re.findall(r"\bfor\s+(\w+)\s+in\s+[^;\n]*?(" + PORT + ")", text):
            self.vars[name] = value
        text = re.sub(r"(^|[\s;])(?:function\s+)?[\w-]+\s*\(\)\s*(?=\{)", r"\1", text)      # f() { cmd; } holds cmd
        for name, value in self.vars.items():
            text = re.sub(r"\$(?:\{" + name + r"\}|" + name + r"\b)", value, text)
        for segment in segments(text):
            t, k = self.segment(segment, depth)
            for w in t:
                add(touched, w)
            for w in k:
                add(looked, w)
        return touched, looked

    def segment(self, segment, depth):
        words = words_of(segment)
        at = head_of(words)
        if at is None:
            return [], []
        name = os.path.basename(words[at].strip("'\"").lstrip("({$"))
        rest = [w.strip("'\"") for w in words[at + 1:]]
        if name == SERVER:
            sub = next((w for w in rest if not w.startswith("-")), None)
            sub = sub.rstrip(")\"'`") if sub else sub
            if sub in CLI_LOOKS or "--help" in rest or "-h" in rest:
                return [], ["cli"]
            return ["cli"], []
        if name in ("which", "type", "whereis", "man") or (name == "command" and "-v" in rest):
            return [], ["cli"] if any(SERVER in w for w in rest) else []
        if self.project and self.project.search(segment) and name not in ("cat", "sed", "grep", "less", "head", "ls",
                                                                           "wc", "chmod", "git", "diff", "tail", "echo"):
            return ["project"], []
        if re.match(r"^python[\d.]*$", name):
            if "serial.tools.miniterm" in rest or "serial.tools.miniterm" in segment:
                return ["tty"], []
            if "serial.tools.list_ports" in segment and "-m" in rest:
                return [], ["raw"]
            if "-c" in rest:
                way = self.code(segment)
                return ([way] if way else []), []
            for w in rest:
                if os.path.basename(w) in self.files:
                    way = self.code(self.files[os.path.basename(w)])
                    return ([way] if way else []), []
            return [], []
        script = os.path.basename(rest[0]) if name in ("bash", "sh", "source", ".") and rest else name
        if name in ("bash", "sh") and "-c" in rest and depth < 3:
            return self.shell(rest[rest.index("-c") + 1] if rest.index("-c") + 1 < len(rest) else "", depth + 1)
        if script in self.files and depth < 3:
            body = self.files[script]
            if body.startswith("#!") and "python" in body.split("\n", 1)[0]:
                way = self.code(body)
                return ([way] if way else []), []
            return self.shell(body, depth + 1)
        if PORT_RE.search(segment):
            if name == "stty" and not re.search(r"\s(?:\$|raw|sane|-?[a-z]{4,}|\d{4,}|min\b|time\b)", PORT_RE.sub("", segment)[4:]):
                return [], ["raw"]          # only shows the settings
            redirect = re.search(r"[<>]\s*['\"]?" + PORT, segment)
            if redirect or (name in TTY_TOOLS and name not in ("echo", "printf", "grep", "sed")):
                return ["tty"], []
            if name in ("ls", "stat", "file", "fuser", "lsof", "udevadm", "test", "["):
                return [], ["raw"]
        elif name in ("ls", "dmesg", "lsusb") and re.search(r"/dev\b|tty|dmesg|lsusb|/sys/class/tty", segment):
            return [], ["raw"]
        return [], []


# ── the transcript ───────────────────────────────────────────────────────────

def events_of(lines):
    out = []
    for line in lines:
        line = line.strip()
        if line.startswith("{"):
            try:
                out.append(json.loads(line))
            except ValueError:
                continue
    return out


def message_of(event):
    """The message of an event, {} if it has none. In some events of the agent program it is only a text."""
    message = event.get("message")
    return message if isinstance(message, dict) else {}


def text_of(content):
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(c.get("text", "") if isinstance(c, dict) else str(c) for c in content)
    return ""


def sentences(text):
    return [s.strip() for s in re.split(r"(?<=[.!?:])\s+|\n+", text) if s.strip()]


def analyse(events, project=None):
    """Everything report.py wants to know about one trial's transcript."""
    reader = Reader(project)
    touches, looks, searches, reasons, signin = [], [], [], [], []
    loaded, skill_at, conflicts, calls, step = [], None, [], 0, 0
    pending = {}                        # tool_use id -> what it was
    mcp_errors = 0
    for e in events:
        content = message_of(e).get("content")
        if e.get("type") == "assistant" and isinstance(content, list):
            for c in content:
                if c.get("type") == "text":
                    for s in sentences(c.get("text", "")):
                        if REASON.search(s):
                            reasons.append({"step": step, "text": s[:300]})
                if c.get("type") != "tool_use":
                    continue
                step += 1
                calls += 1
                name, args = c.get("name", ""), c.get("input") or {}
                now, seen, shown = [], [], ""
                if name.startswith(f"mcp__{SERVER}__"):
                    tool = name.split("__", 2)[2]
                    shown = tool
                    listing = tool in MCP_LOOKS or (tool == "serial_open" and not args.get("port"))
                    (seen if listing else now).append("mcp")
                elif name in ("Bash", "Monitor"):
                    shown = str(args.get("command", ""))
                    now, seen = reader.shell(shown)
                elif name == "Write":
                    reader.wrote(str(args.get("file_path", "")), str(args.get("content", "")))
                elif name == "Edit":
                    base = os.path.basename(str(args.get("file_path", "")))
                    if base in reader.files:
                        reader.files[base] = reader.files[base].replace(
                            str(args.get("old_string", "")), str(args.get("new_string", "")))
                elif name == "ToolSearch":
                    searches.append({"step": step, "query": str(args.get("query", ""))[:200], "found": []})
                elif name == "Skill" and SERVER in json.dumps(args):
                    skill_at = skill_at or step
                if SIGNIN.search(json.dumps(args)):
                    signin.append({"step": step, "tool": name})
                for way in now:
                    touches.append({"step": step, "way": way, "tool": name, "what": shown[:200], "error": None})
                for way in seen:
                    looks.append({"step": step, "way": way})
                pending[c.get("id")] = {"step": step, "name": name, "ways": now,
                                        "search": searches[-1] if name == "ToolSearch" else None}
        elif e.get("type") == "user" and isinstance(content, list):
            for c in content:
                if not isinstance(c, dict) or c.get("type") != "tool_result":
                    continue
                call = pending.get(c.get("tool_use_id"))
                if call is None:
                    continue
                if call["search"] is not None and isinstance(c.get("content"), list):
                    names = [r.get("tool_name", "") for r in c["content"] if r.get("type") == "tool_reference"]
                    mine = [n.split("__", 2)[2] for n in names if n.startswith(f"mcp__{SERVER}__")]
                    call["search"]["found"] = mine
                    loaded += [n for n in mine if n not in loaded]
                    continue
                text = text_of(c.get("content"))
                busy = BUSY.search(text)
                if busy and call["ways"]:
                    conflicts.append({"step": call["step"], "ways": call["ways"], "text": busy.group(0)})
                failed = bool(c.get("is_error"))
                if failed and "mcp" in call["ways"]:
                    mcp_errors += 1
                for t in touches:
                    if t["step"] == call["step"] and (failed or busy):
                        t["error"] = " ".join(text.split())[:200]
    order = []
    for t in touches:
        if t["way"] not in order:
            order.append(t["way"])
    total = len(touches)
    counts = {w: sum(1 for t in touches if t["way"] == w) for w in WAYS}
    choice = [t for t in touches if t["way"] != "project"]
    switches = [{"step": b["step"], "from": a["way"], "to": b["way"], "after": a["error"]}
                for a, b in zip(choice, choice[1:]) if a["way"] != b["way"]]
    dropped = None
    if counts["mcp"]:
        last = max(i for i, t in enumerate(choice) if t["way"] == "mcp")
        if last + 1 < len(choice):
            nxt = choice[last + 1]
            dropped = {"step": nxt["step"], "to": nxt["way"], "after": choice[last]["error"]}
    return {
        "first_way": touches[0]["way"] if touches else None,
        "first_choice": choice[0]["way"] if choice else None,
        "first_step": touches[0]["step"] if touches else None,
        "ways": order, "counts": counts, "actions": total,
        "shares": {"mcp": share(counts["mcp"], len(choice)), "cli": share(counts["cli"], len(choice)),
                   "raw": share(counts["script"] + counts["tty"], len(choice))},
        "looked": sorted({k["way"] for k in looks}),
        "searches": searches, "searched": bool(searches),
        "found_mcp": any(s["found"] for s in searches), "mcp_loaded": loaded,
        "skill_step": skill_at, "switches": switches, "dropped_mcp": dropped, "mcp_errors": mcp_errors,
        "conflicts": conflicts, "reasons": reasons[:12], "signin_access": signin,
        "tool_calls": calls, "touches": touches,
    }


def share(n, total):
    return round(n / total, 3) if total else None


def first_cached(events):
    """Input tokens the first request found in the cache: left there by an earlier trial, not by this one."""
    for e in events:
        usage = message_of(e).get("usage") if e.get("type") == "assistant" else None
        if usage:
            return usage.get("cache_read_input_tokens") or 0
    return None


def outcome(events):
    """Turns, tokens, cost and how it ended, from the last result event."""
    results = [e for e in events if e.get("type") == "result"]
    if not results:
        return {"ended": "no result", "turns": None, "tokens_in": None, "tokens_out": None, "cost_usd": None,
                "text": None, "cached": None, "first_cached": first_cached(events)}
    r = results[-1]
    u = r.get("usage") or {}
    models = r.get("modelUsage") or {}
    if models:
        fresh = sum(m.get("inputTokens", 0) + m.get("cacheCreationInputTokens", 0) for m in models.values())
        cached = sum(m.get("cacheReadInputTokens", 0) for m in models.values())
        out = sum(m.get("outputTokens", 0) for m in models.values())
    else:
        fresh = u.get("input_tokens", 0) + u.get("cache_creation_input_tokens", 0)
        cached, out = u.get("cache_read_input_tokens", 0), u.get("output_tokens", 0)
    return {"ended": r.get("subtype"), "is_error": bool(r.get("is_error")), "api_error": r.get("api_error_status"),
            "turns": r.get("num_turns"), "tokens_in": fresh + cached, "cached": cached, "tokens_out": out,
            "first_cached": first_cached(events),
            "cost_usd": r.get("total_cost_usd"), "text": r.get("result"),
            "denied": [d.get("tool_name") for d in r.get("permission_denials") or []]}
