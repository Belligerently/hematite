# C-runtime stand-in titles (Fedora: mingw64-gcc).
#   crt.exe         mingw's own stdio (printf via __mingw_* then vfprintf)
#   crt-msvcrt.exe  printf/snprintf straight from msvcrt, like MSVC-built titles
#   sys.exe         startup-time kernel/CRT functions (condvars, find, mappings, time...)
MINGW_CC ?= x86_64-w64-mingw32-gcc
OUT      := build
CFLAGS   := -O2 -Wall

all: $(OUT)/crt.exe $(OUT)/crt-msvcrt.exe $(OUT)/sys.exe

$(OUT):
	mkdir -p $@

$(OUT)/crt.exe: crt.c | $(OUT)
	$(MINGW_CC) $(CFLAGS) $< -o $@

$(OUT)/crt-msvcrt.exe: crt.c | $(OUT)
	$(MINGW_CC) $(CFLAGS) -D__USE_MINGW_ANSI_STDIO=0 $< -o $@

$(OUT)/sys.exe: sys.c | $(OUT)
	$(MINGW_CC) $(CFLAGS) -D__USE_MINGW_ANSI_STDIO=0 $< -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
