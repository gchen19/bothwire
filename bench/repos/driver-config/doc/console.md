# Console of the sensor board

A text shell. `sensor get <n>` (n from 0 to 7) answers with one line:

    sensor 3: temp=21.50 C

then the shell shows its prompt again. The shell echoes what is typed.

The serial settings differ between board revisions: 8N1 always, the speed is one of
9600, 19200, 38400, 57600 and 115200, and the line ending is CR, LF or CRLF.
