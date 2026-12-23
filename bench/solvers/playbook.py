"""Hand-written strategies for the ten tasks, shared by both reference solvers.

Each takes the task view and one Shell per port and returns the answer dict.
The transport (termios pty, or the bothwire CLI) is the Shell's link, so the two
reference solvers differ only in how bytes move, which is the point: they prove
the oracle and the device, and isolate the transport.
"""
import hashlib
import re
import zlib

from .shell import ShellError, clean, printable

FLASH_SIZE = 4096

# Most likely first; then the rest of the standard rates.
BAUD_CANDIDATES = [115200, 9600, 57600, 921600, 19200, 38400, 230400, 460800,
                   4800, 2400, 1200, 1000000, 500000, 576000, 1500000, 2000000]


def need(m, what, resp):
    if not m:
        raise ShellError(f"could not find {what} in {resp.lines!r}")
    return m


def find_prompt(task, shells):
    sh = shells[0]
    return {"prompt": sh.sync().decode("utf-8", "replace")}


def run_and_parse(task, shells):
    sh = shells[0]
    sh.sync()
    up = sh.command("kernel uptime")
    s3 = sh.command("sensor get 3")
    m_up = need(up.find(r"Uptime:\s*(\d+)\s*ms"), "the uptime", up)
    m_s3 = need(s3.find(r"sensor 3:\s*temp=(-?\d+(?:\.\d+)?)"), "sensor 3", s3)
    return {"uptime_ms": int(m_up.group(1)), "sensor_3": float(m_s3.group(1))}


def parse_devices(resp):
    out = []
    for ln in resp.lines:
        m = re.match(r"^\s*-\s+(\S+)\s+\((\w+)\)\s*$", ln)
        if m:
            out.append({"name": m.group(1), "status": m.group(2)})
    if not out:
        raise ShellError(f"no devices in {resp.lines!r}")
    return out


def device_inventory(task, shells):
    sh = shells[0]
    sh.sync()
    return {"devices": parse_devices(sh.command("device list"))}


def boot_log(task, shells):
    sh = shells[0]
    sh.sync()
    resp = sh.command("reboot", timeout=20.0)
    # Boot noise can precede the banner; read the fw line after it.
    i = resp.text.find(b"*** Booting")
    m = re.search(rb"(?:^|[\r\n])fw (\S+) build", resp.text[max(i, 0):])
    if i < 0 or not m:
        raise ShellError(f"no boot banner in {resp.text[-300:]!r}")
    return {"fw_version": m.group(1).decode()}


def flash_and_verify(task, shells):
    sh = shells[0]
    p = task.params
    addr, data = p["addr"], bytes.fromhex(p["data"])
    sh.sync()
    w = sh.command(f"flash write 0x{addr:x} {data.hex()}")
    need(w.find(rf"wrote {len(data)} bytes"), "the write confirmation", w)
    r = sh.command(f"flash read 0x{addr:x} {len(data)}")
    readback = next((ln.strip().lower() for ln in r.lines if re.fullmatch(r"\s*[0-9a-fA-F]+\s*", ln)), "")
    c = sh.command("flash crc")
    m = need(c.find(r"crc32\s+0x([0-9a-fA-F]{8})"), "the CRC", c)
    crc = int(m.group(1), 16)
    image = bytearray(b"\xff" * FLASH_SIZE)
    image[addr:addr + len(data)] = data
    expected = zlib.crc32(bytes(image))
    return {"crc32": f"0x{crc:08x}", "verified": readback == data.hex() and crc == expected}


def recover_hung(task, shells):
    sh = shells[0]
    sh.sync()                      # sends Ctrl-C when empty lines get no answer
    v = sh.command("version")
    m = need(v.find(r"^fw (\S+) build"), "the fw line", v)
    return {"fw_version": m.group(1)}


def binary_dump(task, shells):
    sh = shells[0]
    n = task.params["length"]
    sh.sync()
    data = sh.binary(f"hexdump {n}", n)
    return {"sha256": hashlib.sha256(data).hexdigest()}


def find_baud(task, shells):
    sh = shells[0]
    for rate in BAUD_CANDIDATES:
        try:
            sh.link.set_baud(rate)
        except (ValueError, AttributeError, OSError):
            continue                    # this platform can't name that rate
        sh.drain(max_s=0.5)
        sh._write(b"\r\n")
        out = clean(sh.read_settled(0.12, 0.5))
        # At a wrong rate the shell hears nothing (silence) and anything it
        # says arrives as junk; at the right one an empty line gets a prompt.
        if not out.strip() or not printable(out):
            continue
        try:
            sh.prompt = None
            sh.sync()
            v = sh.command("version", timeout=5.0)
        except ShellError:
            continue
        if v.find(r"Zephyr|^fw "):
            return {"baud": rate}
    raise ShellError("no candidate baud rate got an answer")


def noisy_command(task, shells):
    sh = shells[0]
    sh.sync()
    resp = sh.command(task.params["command"])
    return {"output": [ln.rstrip() for ln in resp.lines]}


def two_ports(task, shells):
    a, b = shells
    a.sync()
    t = a.command("token")
    m = need(t.find(r"token:\s*([0-9a-fA-F]+)"), "the token", t)
    token = m.group(1)
    b.sync()
    s = b.command(f"store {token}")
    need(s.find(rf"stored {len(token)} chars"), "the store confirmation", s)
    return {"token": token}


PLAYBOOK = {
    "find-prompt": find_prompt,
    "run-and-parse": run_and_parse,
    "device-inventory": device_inventory,
    "boot-log": boot_log,
    "flash-and-verify": flash_and_verify,
    "recover-hung": recover_hung,
    "binary-dump": binary_dump,
    "find-baud": find_baud,
    "noisy-command": noisy_command,
    "two-ports": two_ports,
}


def solve(task, shells):
    fn = PLAYBOOK.get(task.id)
    if fn is None:
        raise ShellError(f"no reference strategy for task {task.id!r}")
    return fn(task, shells)
