# bothwire (Python client)

Drive a serial session that is open in [Bothwire](https://github.com/gchen19/bothwire)
from a Python script. Everything the script sends and receives also shows in the
app's terminal, hex view and logs. No dependencies; Python 3.9 or later.

From a checkout of the Bothwire repository:

```bash
pip install ./python
```

```python
from bothwire import Bothwire

with Bothwire() as ser:     # the session in BOTHWIRE_SOCKET
    ser.send("AT\r\n")
    print(ser.wait_for("OK", timeout=5))
```

`wait_for` also finds text from before the send. `ser.send_and_expect("AT\r\n", "OK")`
does not: it clears the buffer first.

If the answer does not come in time, a wait raises `TimeoutError`. If the session cannot
do what a call asks, for example because the device is gone, the call raises
`BothwireError` with the reason.

Run it with **Script** in the app's toolbar, or with `bothwire script run my_test.py`.
Both set `BOTHWIRE_SOCKET` to the session's address.

The full API and more examples are in
[PythonScriptingBridge.md](https://github.com/gchen19/bothwire/blob/main/docs/PythonScriptingBridge.md)
and [`examples/`](https://github.com/gchen19/bothwire/tree/main/python/examples).

Licensed under the Apache License 2.0.
