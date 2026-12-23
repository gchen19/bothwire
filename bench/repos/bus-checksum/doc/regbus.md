# Register bus

19200 baud, 8N1. The unit's address is 0x11. All numbers are big-endian except the CRC,
which is sent low byte first.

Request:   `11 03 reg(2) count(2) crc(2)`, count from 1 to 32
Answer:    `11 03 bytes(1) values(2 each) crc(2)`

The unit does not answer a request with a wrong CRC.

Every two seconds the unit also sends a heartbeat on its own:
`11 65 uptime(4) crc(2)`.

The CRC is a CRC-16 with the reflected polynomial 0xA001 over everything before it.
Each product line has its own start value, so that units of one line ignore the masters
of another. The value for this unit was not recorded.

Registers from 0x0F00 on are a self-test block: the unit damages its answers on purpose,
so that a master can check that it notices.
