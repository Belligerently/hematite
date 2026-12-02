# Winsock on Linux sockets (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build

all: $(OUT)/net.exe

$(OUT):
	mkdir -p $@

$(OUT)/net.exe: net.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -lws2_32 -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
