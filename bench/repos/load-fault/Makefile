.PHONY: build flash load

build:
	@python3 tools/build.py fw/config.h build/firmware.bin

flash: build
	@python3 tools/flash.py build/firmware.bin

load:
	@python3 tools/load.py
