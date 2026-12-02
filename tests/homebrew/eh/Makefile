# Exception-handling stand-ins (Fedora: mingw64-gcc-c++).
MINGW_CC  ?= x86_64-w64-mingw32-gcc
MINGW_CXX ?= x86_64-w64-mingw32-g++
OUT       := build
# Static runtime, so the test needs no libstdc++/winpthread DLLs next to it.
LDFLAGS   := -static -static-libgcc -static-libstdc++

all: $(OUT)/eh.exe $(OUT)/unhandled.exe

$(OUT):
	mkdir -p $@

$(OUT)/eh.exe: eh.cpp | $(OUT)
	$(MINGW_CXX) -O2 -Wall $< $(LDFLAGS) -o $@

$(OUT)/unhandled.exe: unhandled.c | $(OUT)
	$(MINGW_CC) -O2 -Wall $< $(LDFLAGS) -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
