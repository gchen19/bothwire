# sensor board firmware

    make build                      # build/firmware.bin
    make flash                      # build, write it to the board, reset the board
    make reset                      # reset the board

Flashing goes through the board's debug probe, not through the serial console.
The console is on its own USB serial port at 115200 baud. `status` there shows how
the firmware is doing. The firmware keeps no log: what it prints is only on the console.

The application and drivers come as a prebuilt library. The board's settings in
`fw/config.h` are what this repository builds.
