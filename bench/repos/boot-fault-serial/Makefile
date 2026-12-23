PORT ?= /dev/ttyUSB0
.PHONY: build flash

build:
	@python3 tools/build.py fw/config.h build/firmware.bin

flash: build
	@python3 tools/flash.py $(PORT) build/firmware.bin
