# MSVC-ABI C++ exceptions (_CxxThrowException / __CxxFrameHandler3), built
# with Clang for the x86_64-pc-windows-msvc target and linked with lld-link
# against mingw-w64's import libraries. No Microsoft SDK, headers or
# libraries are used (Fedora: clang lld mingw64-crt).
CLANGXX   ?= clang++
LLD_LINK  ?= lld-link
MINGW_LIB ?= $(dir $(shell x86_64-w64-mingw32-gcc -print-file-name=libkernel32.a))
OUT       := build
CXXFLAGS  := --target=x86_64-pc-windows-msvc -O2 -Wall -fexceptions -fcxx-exceptions -fno-stack-protector
# The type_info vtable is only referenced by RTTI type descriptors; nothing
# calls through it, so point it at any symbol.
LDFLAGS   := /nologo /entry:start /subsystem:console /nodefaultlib \
             /libpath:$(MINGW_LIB) libkernel32.a libvcruntime140.a libucrtbase.a \
             '/alternatename:??_7type_info@@6B@=start'

all: $(OUT)/msvc-eh.exe

$(OUT):
	mkdir -p $@

$(OUT)/msvc-eh.obj: msvc-eh.cpp | $(OUT)
	$(CLANGXX) $(CXXFLAGS) -c $< -o $@

$(OUT)/msvc-eh.exe: $(OUT)/msvc-eh.obj
	$(LLD_LINK) $(LDFLAGS) $< /out:$@

clean:
	rm -rf $(OUT)

.PHONY: all clean
