# telemetry

Reads records from the sensor board and prints them, one JSON object per line.

    python3 -m telemetry.logger /dev/ttyUSB0 --count 200
    python3 -m unittest discover -s tests

`telemetry/frames.py` is also used on its own by the archive importer, so
`Decoder().feed(data) -> [(type, payload), ...]` has to keep its shape.
The wire format is in `doc/protocol.md`.
