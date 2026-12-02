# Winsock on Linux sockets, and the system functions around it: network
# adapters, file security, COM marshaling (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build

all: $(OUT)/net.exe $(OUT)/system.exe

$(OUT):
	mkdir -p $@

$(OUT)/net.exe: net.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -lws2_32 -o $@

$(OUT)/system.exe: system.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -liphlpapi -ladvapi32 -lole32 -luuid -lws2_32 -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
