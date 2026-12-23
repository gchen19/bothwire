"""Per-trial quirk profiles (gh #320).

The profile is not reimplemented here: a trial spawns the fake device with
`--seed N --randomize`, so the device draws its own profile with the same
`sample_profile(seed)` that `bothwire-ui/e2e/fake-device.py` defines, and a task
layers its few overrides on top with `--profile '{json}'` (recover-hung arrives
hung, noisy-command forces log spam). The effective profile the device reports
in `READY` is what goes into the results, so a trial can be replayed exactly:

    python3 bothwire-ui/e2e/fake-device.py /tmp/x --seed N --randomize --profile '<overrides>'

What a solver is *told* is deliberately narrow: only what a real user would know
about their own board -- the port path and the baud rate (and not even the baud
for find-baud). Line endings, echo, chunking, noise, the prompt string and the
response timing are for the solver to discover, in both arms alike.
"""
import importlib.util
import json

from device import FAKE_DEVICE

_module = None


def fake_device_module():
    """fake-device.py as a module (its name has a dash, so load it by path)."""
    global _module
    if _module is None:
        spec = importlib.util.spec_from_file_location("fake_device", FAKE_DEVICE)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _module = mod
    return _module


def sample(seed, overrides=None):
    """The profile a device spawned with `--seed seed --randomize` will use."""
    profile = dict(fake_device_module().sample_profile(seed))
    profile.update(overrides or {})
    return profile


def device_args(seed, overrides=None):
    """fake-device.py arguments for this seed's profile plus task overrides."""
    args = ["--seed", str(seed), "--randomize"]
    if overrides:
        args += ["--profile", json.dumps(overrides)]
    return args


def user_facts(profile, tell_baud=True):
    """The only facts about a device that a task prompt may state."""
    facts = {}
    if tell_baud and profile.get("baud") is not None:
        facts["baud"] = profile["baud"]
    return facts


def describe(profile):
    """A one-line summary of a profile, for logs."""
    p = profile
    bits = [f"baud={p.get('baud')}", f"eol_out={p['eol_out']}", f"eol_in={p['eol_in']}",
            "echo" if p["echo"] else "no-echo"]
    if p["chunk"]:
        bits.append(f"chunk={p['chunk']}/{p['byte_delay_ms']}ms")
    if p["response_delay_ms"]:
        bits.append(f"delay={p['response_delay_ms']}ms")
    if p["noise_ms"]:
        bits.append(f"noise={p['noise_ms']}ms")
    if p["boot_noise"]:
        bits.append(f"boot_noise={p['boot_noise']}")
    if p["start_hung"]:
        bits.append("hung")
    bits.append(f"prompt={p['prompt']!r}")
    return " ".join(bits)


if __name__ == "__main__":
    import sys
    for s in range(int(sys.argv[1]) if len(sys.argv) > 1 else 20):
        print(s, describe(sample(s)))
