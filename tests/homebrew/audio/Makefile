# XAudio2 through Hematite's mixer (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build

all: $(OUT)/audio.exe

$(OUT):
	mkdir -p $@

$(OUT)/audio.exe: audio.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< -static -lxaudio2_9 -lole32 -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
