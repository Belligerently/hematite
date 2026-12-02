# Direct3D 11 on Hematite's Vulkan backend (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build

all: $(OUT)/d3d11.exe $(OUT)/window.exe

$(OUT):
	mkdir -p $@

$(OUT)/d3d11.exe: d3d11.c shaders.h | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -ld3d11 -ldxgi -ldxguid -o $@

$(OUT)/window.exe: window.c shaders.h | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -ld3d11 -ldxgi -ldxguid -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
