# Direct3D 11 on Hematite's Vulkan backend (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build

all: $(OUT)/d3d11.exe

$(OUT):
	mkdir -p $@

$(OUT)/d3d11.exe: d3d11.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -ld3d11 -ldxguid -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
