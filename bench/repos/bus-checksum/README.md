# regbus

    python3 -m regbus /dev/ttyUSB0 0x0010 4      # four registers from 0x0010 on

`Client(port).read(reg, count)` returns a list of integers. It raises `Timeout` when
the unit does not answer and `CrcError` when an answer is damaged. The protocol is
in `doc/regbus.md`.
