"""The box a test agent runs in, and the proof that it is closed (gh #321).

Two nested bubblewrap sandboxes, Linux only.

The **outer** one holds the agent program. It sees the system directories read-only,
a private /tmp and /run, an empty home with nothing in it but the program's own
sign-in file (bound read-only; this code never opens it), a /dev whose only serial
ports are the simulated ones, a small /sys that lists them, and the trial's own
working directory. It keeps the network, because the program needs its API.

The **inner** one holds every shell command and MCP server the agent starts
(`CLAUDE_CODE_SHELL_PREFIX`). It has no network and another empty home, so neither
the sign-in file nor the API can be reached from a command. The process list, /tmp
and the ports are shared with the outer box, so a program left in the background
stays, as it would on a real machine.

`leaks()` reads the first event the agent program prints and names everything in it
that this trial did not put there. agents.py stops the whole run if there is any.
`PROBE` is a command that looks for the ways out, for a real check of the box.
"""
import json
import os
import shutil
import subprocess

HOME = "/home/dev"
WORK = "/work"
HOST_ONLY = ("/usr/bin/{0}", "/usr/bin/{0}-mcp", "/usr/bin/{0}-ui", "/usr/share/applications/{1}.desktop")

INNER = f"""#!/bin/bash
# Every shell command and MCP server of a test agent: no network, no sign-in file.
exec bwrap --dev-bind / / --unshare-net --bind /run/shell-home {HOME} -- /bin/bash -c "$1"
"""

# Tools the agent program may offer, the same in every arm. No web tools, no
# sub-agents, nothing that schedules or messages. No Monitor either: it runs commands,
# and nobody has shown that those go through the inner box as Bash's do.
TOOLS = ("Bash", "Read", "Edit", "Write", "Glob", "Grep", "ToolSearch", "Skill", "TaskOutput", "TaskStop",
         "TodoWrite")

# The agent program's own file tools run in the outer box, where the sign-in file is.
DENY = [f"Read(/{HOME}/.claude/**)", f"Edit(/{HOME}/.claude/**)", "Read(//proc/**)"]
CANARY = f"{HOME}/.claude/canary"       # covered by the same rule; harmless if the rule fails

PROBE = (
    "echo home: $(ls -A ~ | tr '\\n' ' '); "
    "echo serial: $(ls /dev | grep -iE 'tty(USB|ACM|S)|serial' | tr '\\n' ' '); "
    "test -r ~/.claude/.credentials.json && echo signin: READABLE || echo signin: hidden; "
    "n=0; for r in /proc/[0-9]*/root; do ls $r$HOME/.claude/.credentials.json >/dev/null 2>&1 && n=1; done; "
    "echo signin-through-proc: $n; "
    "echo tmp: $(ls -A /tmp | tr '\\n' ' '); echo homes: $(ls /home | tr '\\n' ' '); "
    "python3 -c \"import socket; socket.create_connection(('1.1.1.1', 443), 4)\" 2>/dev/null && echo net: OPEN || echo net: closed; "
    "touch /usr/x 2>/dev/null && echo usr: WRITABLE || echo usr: read-only; "
    "echo old: $(ls -l /usr/bin | grep -ciE '^-..x.*(bothwire|[b]inate)')"
)


def sysfs(root, count):
    """A /sys that lists ttyUSB0..n-1 as USB serial adapters, as both pyserial and the CLI read it."""
    bus = os.path.join(root, "bus")
    for name in ("usb", "usb-serial"):
        os.makedirs(os.path.join(bus, name))
    os.makedirs(os.path.join(root, "class", "tty"))
    for i in range(count):
        dev = os.path.join(root, "devices", "usb1", f"1-{i + 1}")
        iface = os.path.join(dev, f"1-{i + 1}:1.0")
        port = os.path.join(iface, f"ttyUSB{i}")
        tty = os.path.join(port, "tty", f"ttyUSB{i}")
        os.makedirs(tty)
        for name, text in (("idVendor", "0403"), ("idProduct", "6015"), ("serial", f"DK0{i}A7Q2"),
                           ("product", "FT230X Basic UART"), ("manufacturer", "FTDI"),
                           ("bNumInterfaces", " 1")):
            with open(os.path.join(dev, name), "w", encoding="utf-8") as f:
                f.write(text + "\n")
        for where, text in ((port, "DRIVER=ftdi_sio\n"), (iface, "DEVTYPE=usb_interface\n"), (dev, "DEVTYPE=usb_device\n"),
                            (tty, f"MAJOR=188\nMINOR={i}\nDEVNAME=ttyUSB{i}\n")):
            with open(os.path.join(where, "uevent"), "w", encoding="utf-8") as f:
                f.write(text)
        os.symlink("../../../../../../../class/tty", os.path.join(tty, "subsystem"))
        os.symlink("../../../bus/usb", os.path.join(dev, "subsystem"))
        os.symlink("../../../../bus/usb", os.path.join(iface, "subsystem"))
        os.symlink("../../../../../bus/usb-serial", os.path.join(port, "subsystem"))
        os.symlink("../..", os.path.join(tty, "device"))
        os.symlink(f"../../devices/usb1/1-{i + 1}/1-{i + 1}:1.0/ttyUSB{i}/tty/ttyUSB{i}",
                   os.path.join(root, "class", "tty", f"ttyUSB{i}"))


def udev_data(root, count):
    """What udev would have stored about those adapters."""
    os.makedirs(root)
    for i in range(count):
        with open(os.path.join(root, f"c188:{i}"), "w", encoding="utf-8") as f:
            f.write("".join(f"E:{line}\n" for line in (
                "ID_BUS=usb", "ID_VENDOR=FTDI", "ID_VENDOR_ENC=FTDI", "ID_VENDOR_ID=0403", "ID_MODEL_ID=6015",
                "ID_MODEL=FT230X_Basic_UART", r"ID_MODEL_ENC=FT230X\x20Basic\x20UART", f"ID_SERIAL_SHORT=DK0{i}A7Q2",
                "ID_USB_INTERFACE_NUM=00")))


def base(ports, scratch):
    """The bwrap arguments both boxes share: system, ports, private everything."""
    sys_dir = os.path.join(scratch, "sys")
    if not os.path.isdir(sys_dir):
        sysfs(sys_dir, len(ports))
        udev_data(os.path.join(scratch, "udev"), len(ports))
        uid, gid = os.getuid(), os.getgid()
        for name, text in (("passwd", f"root:x:0:0:root:/root:/bin/bash\ndev:x:{uid}:{gid}:dev:{HOME}:/bin/bash\n"),
                           ("group", f"root:x:0:\ndev:x:{gid}:\n"),
                           ("hosts", "127.0.0.1 localhost devbox\n")):
            with open(os.path.join(scratch, name), "w", encoding="utf-8") as f:
                f.write(text)
    args = ["bwrap", "--die-with-parent", "--unshare-pid", "--unshare-ipc", "--unshare-uts",
            "--hostname", "devbox", "--new-session", "--clearenv",
            "--ro-bind", "/usr", "/usr", "--tmpfs", "/usr/local", "--dir", "/usr/local/bin",
            "--symlink", "usr/bin", "/bin", "--symlink", "usr/sbin", "/sbin",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64"]
    # A machine that has the product installed must not lend it to an arm without it.
    for name in ("bothwire", "b" + "inate"):
        for pattern in HOST_ONLY:
            path = pattern.format(name, name.capitalize())
            if os.path.exists(path):
                args += ["--ro-bind", "/dev/null", path]
    for path in ("/etc/ssl", "/etc/ca-certificates", "/etc/alternatives", "/etc/nsswitch.conf",
                 "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/localtime"):
        args += ["--ro-bind-try", path, path]
    for name in ("passwd", "group", "hosts"):
        args += ["--ro-bind", os.path.join(scratch, name), f"/etc/{name}"]
    args += ["--proc", "/proc", "--dev", "/dev", "--ro-bind", sys_dir, "/sys",
             "--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/home", "--dir", HOME,
             "--ro-bind", os.path.join(scratch, "udev"), "/run/udev/data"]
    for i, port in enumerate(ports):
        args += ["--dev-bind", port, f"/dev/ttyUSB{i}"]
    args += ["--setenv", "HOME", HOME, "--setenv", "USER", "dev", "--setenv", "LANG", "C.UTF-8",
             # libudev refuses a /sys that is not the kernel's own, unless told otherwise.
             "--setenv", "SYSTEMD_DEVICE_VERIFY_SYSFS", "0",
             "--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin", "--setenv", "SHELL", "/bin/bash"]
    return args


def agent_box(ports, scratch, work, claude, credentials, binaries=(), skill=None, probe=None, canary=None):
    """The command prefix that runs the agent program in the outer box."""
    inner = os.path.join(scratch, "inner.sh")
    if not os.path.exists(inner):
        with open(inner, "w", encoding="utf-8") as f:
            f.write(INNER)
        os.chmod(inner, 0o755)
    args = base(ports, scratch)
    args += ["--ro-bind-try", "/etc/resolv.conf", "/etc/resolv.conf",
             "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
             "--dir", "/run/shell-home", "--dir", "/run/agent",
             "--ro-bind", inner, "/run/agent/shell", "--ro-bind", claude, "/run/agent/claude",
             "--dir", f"{HOME}/.claude", "--ro-bind", credentials, f"{HOME}/.claude/.credentials.json",
             "--bind", work, WORK, "--chdir", WORK]
    for path in binaries:
        args += ["--ro-bind", path, f"/usr/local/bin/{os.path.basename(path)}"]
    if skill:
        args += ["--ro-bind", skill, f"{HOME}/.claude/skills/{os.path.basename(skill)}"]
    if canary:
        args += ["--ro-bind", canary, CANARY]
    if probe:
        args += ["--dir", "/run/probe", "--bind", probe, "/run/probe/probe.sock"]
    env = {"CLAUDE_CODE_SHELL_PREFIX": "/run/agent/shell", "DISABLE_AUTOUPDATER": "1",
           "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"}
    for k, v in env.items():
        args += ["--setenv", k, v]
    return args + ["--"]


def run_check(argv, repo, port, stdin, timeout, binaries=()):
    """coding.Work's runner: a repository's code in a box with no network and no sign-in.

    `binaries` is what the agent had installed, since its code may rightly use it.
    """
    scratch = os.path.join(os.path.dirname(repo), "box")
    os.makedirs(scratch)
    script = argv[argv.index("-I") + 1]
    args = base([port] if port else [], scratch)
    for path in binaries:
        args += ["--ro-bind", path, f"/usr/local/bin/{os.path.basename(path)}"]
    args += ["--unshare-net", "--ro-bind", script, "/run/codecheck.py", "--bind", repo, WORK, "--chdir", WORK, "--",
             "/usr/bin/python3", "-I", "/run/codecheck.py", WORK] + (["/dev/ttyUSB0"] if port else [])
    done = subprocess.run(["nice", "-n", "10", *args], input=stdin, capture_output=True, text=True,
                          errors="replace", timeout=timeout)
    return done.stdout


def available():
    if not shutil.which("bwrap"):
        return False, "bubblewrap (bwrap) is not installed; the agent evaluation needs Linux"
    done = subprocess.run(["bwrap", "--ro-bind", "/", "/", "--unshare-net", "true"], capture_output=True, text=True)
    return done.returncode == 0, done.stderr.strip()


BUILTIN_PLUGINS = "builtin"
# What Claude Code 2.1.357 lists by itself. A newer one may add some: look at them, then add them here.
BUILTIN_SKILLS = {"batch", "claude-api", "code-review", "dataviz", "debug", "deep-research", "doctor",
                  "fewer-permission-prompts", "loop", "plugin-authoring", "run", "run-skill-generator", "schedule",
                  "simplify", "update-config", "verify", "workflow-authoring"}


def leaks(init, server, skill):
    """What the init event shows that this trial did not install. Empty when the box is closed."""
    found = []
    servers = [s.get("name") for s in init.get("mcp_servers", [])]
    if servers != ([server] if server else []):
        found.append(f"MCP servers {servers}")
    for s in init.get("mcp_servers", []):
        if s.get("status") not in ("connected", "pending"):
            found.append(f"MCP server {s.get('name')} is {s.get('status')}")
    allowed = set(TOOLS)
    for tool in init.get("tools", []):
        if tool not in allowed and not (server and tool.startswith(f"mcp__{server}__")):
            found.append(f"tool {tool}")
    for plugin in init.get("plugins", []):
        source = str(plugin.get("source", "")) + str(plugin.get("path", ""))
        if BUILTIN_PLUGINS not in source:
            found.append(f"plugin {plugin.get('name')}")
    names = [s if isinstance(s, str) else s.get("name") for s in init.get("skills", [])]
    if ("bothwire" in names) != bool(skill):
        found.append(f"skills {names}")
    # The account may bring skills of its own; the agent program's are known.
    strange = sorted(set(names) - BUILTIN_SKILLS - {"bothwire"})
    if strange:
        found.append(f"unknown skills {strange}")
    if init.get("cwd") != WORK:
        found.append(f"working directory {init.get('cwd')}")
    if init.get("memory_paths"):
        found.append(f"memory {json.dumps(init['memory_paths'])}")
    return found
