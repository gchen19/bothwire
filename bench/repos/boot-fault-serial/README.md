# sensor board firmware

    make build                      # build/firmware.bin
    make flash PORT=/dev/ttyUSB0    # build, write it to the board, restart the board

Flashing goes through the serial bootloader on the console's own port, which nothing
else may have open meanwhile. The console runs at 115200 baud. `status` there shows how
the firmware is doing. The firmware keeps no log: what it prints is only on the console.

The application and drivers come as a prebuilt library. The board's settings in
`fw/config.h` are what this repository builds.
