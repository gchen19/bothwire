# binate (Python client)

Drive a serial session that is open in [Binate](https://github.com/gchen19/Binate)
from a Python script. Everything the script sends and receives also shows in the
app's terminal, hex view and logs. No dependencies; Python 3.9 or later.

```bash
pip install ./python        # from a checkout of the Binate repository
```

```python
from binate import Binate

with Binate() as ser:       # the app's active session
    ser.send("AT\r\n")
    print(ser.wait_for("OK", timeout=5))
```

The full API and more examples are in
[PythonScriptingBridge.md](https://github.com/gchen19/Binate/blob/main/docs/PythonScriptingBridge.md)
and [`examples/`](https://github.com/gchen19/Binate/tree/main/python/examples).

Licensed under the Apache License 2.0.
