.PHONY: build flash reset

build:
	@python3 tools/build.py fw/config.h build/firmware.bin

flash: build
	@python3 tools/flash.py build/firmware.bin

reset:
	@python3 tools/flash.py --reset
