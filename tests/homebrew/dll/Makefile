# Guest DLL loading (Fedora: mingw64-gcc-c++).
#   core.dll    - imported by main.exe: functions, data, an ordinal-only
#                 export and a forwarder to helper.dll
#   helper.dll  - only reached through core.dll's forwarder
#   plugin.dll  - loaded at run time with LoadLibrary; throws C++ exceptions
MINGW_CC  ?= x86_64-w64-mingw32-gcc
MINGW_CXX ?= x86_64-w64-mingw32-g++
OUT       := build
STATIC    := -static -static-libgcc -static-libstdc++

all: $(OUT)/main.exe $(OUT)/plugin.dll

$(OUT):
	mkdir -p $@

$(OUT)/helper.dll: helper.c | $(OUT)
	$(MINGW_CC) -O2 -Wall -shared $< $(STATIC) -o $@ -Wl,--out-implib,$(OUT)/libhelper.a

$(OUT)/core.dll: core.c core.def $(OUT)/helper.dll | $(OUT)
	$(MINGW_CC) -O2 -Wall -shared core.c core.def -L$(OUT) -lhelper $(STATIC) -o $@ -Wl,--out-implib,$(OUT)/libcore.a

$(OUT)/plugin.dll: plugin.cpp | $(OUT)
	$(MINGW_CXX) -O2 -Wall -shared $< $(STATIC) -o $@

$(OUT)/main.exe: main.cpp $(OUT)/core.dll | $(OUT)
	$(MINGW_CXX) -O2 -Wall $< -L$(OUT) -lcore $(STATIC) -o $@

clean:
	rm -rf $(OUT)

.PHONY: all clean
