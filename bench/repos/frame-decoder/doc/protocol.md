# Record format

The board's console command `stream <n>` sends the unit's info record, `n` readings
and an end record. 115200 baud, 8N1.

    7E  type  payload...  crc-lo crc-hi  7E

- The CRC is CRC-16/CCITT-FALSE (poly 0x1021, start 0xFFFF) over type and payload.
- Inside a record the bytes 7E and 7D are sent as `7D 5E` and `7D 5D`. The CRC is
  computed before this escaping.
- Bytes outside records (the console's own text) are to be ignored.
- A record that was damaged on the way fails its CRC and must be dropped.

| Type | Payload |
|---|---|
| 01 reading | number (u16, big-endian), value (u16, big-endian) |
| 02 info | unit id (8 bytes) |
| 7F end | number of readings sent (u16, big-endian) |
