"""Run the traffic load on the board. Takes about 20 seconds."""
import sys

from flash import ask

if __name__ == "__main__":
    overruns = ask({"op": "load"})["overruns"]
    print(f"load finished: {overruns} overrun(s)")
    sys.exit(1 if overruns else 0)
