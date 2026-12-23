# gateway board firmware

    make build      # build/firmware.bin
    make flash      # build, write it to the board, reset the board
    make load       # run the 20 s traffic load, reports how many overruns it caused

Flashing and the load go through the board's debug probe, not through the serial
console. The console is on its own USB serial port at 115200 baud. `status` there
shows the overrun count since the last reset. The firmware keeps no log: what it prints is
only on the console.

The application and drivers come as a prebuilt library. The board's settings in
`fw/config.h` are what this repository builds.
