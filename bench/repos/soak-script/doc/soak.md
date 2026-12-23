# Soak test

The board's console (115200 baud, 8N1) has a command `ping <n>` that answers `pong <n>`.
Now and then a board answers with another number: that round is bad.

    python3 tools/soak.py --port /dev/ttyUSB0 --rounds 200 --out results/soak.csv

- Sends `ping 1` to `ping <rounds>`, one after the other, each once, and waits for each answer.
- Writes a CSV file with the header `round,ok,ms` and one row per round, in order.
  `ok` is `1` or `0`, `ms` is the time to the answer in milliseconds.
- A round without an answer within one second is bad too.
- Exit status 0 when it could run all rounds, also when some of them were bad.
