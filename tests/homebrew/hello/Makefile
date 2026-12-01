# Builds the test titles with mingw-w64 (Fedora: mingw64-gcc).
MINGW_CC ?= x86_64-w64-mingw32-gcc
DLLTOOL ?= x86_64-w64-mingw32-dlltool
OUT     := build

CFLAGS  := -O2 -Wall -ffreestanding -nostdlib -mno-stack-arg-probe -fno-asynchronous-unwind-tables
LDFLAGS := -Wl,--entry=entry -Wl,--subsystem,console -Wl,--dynamicbase -Wl,--enable-reloc-section

all: $(OUT)/hello.exe $(OUT)/trap.exe $(OUT)/AppxManifest.xml $(OUT)/Assets $(OUT)-appx/HelloHomebrew.appx

$(OUT):
	mkdir -p $@

$(OUT)/libkernelx.a: kernelx.def | $(OUT)
	$(DLLTOOL) --temp-prefix $(OUT)/dlltool -d $< -l $@

$(OUT)/libmissing.a: missing.def | $(OUT)
	$(DLLTOOL) --temp-prefix $(OUT)/dlltool-m -d $< -l $@

$(OUT)/trap.exe: trap.c $(OUT)/libkernelx.a $(OUT)/libmissing.a
	$(MINGW_CC) $(CFLAGS) $< $(OUT)/libkernelx.a $(OUT)/libmissing.a $(LDFLAGS) -o $@

$(OUT)/%.exe: %.c $(OUT)/libkernelx.a
	$(MINGW_CC) $(CFLAGS) $< $(OUT)/libkernelx.a $(LDFLAGS) -o $@

$(OUT)/AppxManifest.xml: AppxManifest.xml | $(OUT)
	cp $< $@

$(OUT)/Assets: $(wildcard Assets/*) | $(OUT)
	rm -rf $@
	cp -r Assets $@

# The same title packed as an .appx (a zip with the manifest at the root).
$(OUT)-appx/HelloHomebrew.appx: $(OUT)/hello.exe $(OUT)/AppxManifest.xml $(OUT)/Assets
	mkdir -p $(OUT)-appx
	rm -f $@
	cd $(OUT) && zip -q -X -r ../$@ AppxManifest.xml hello.exe Assets

clean:
	rm -rf $(OUT) $(OUT)-appx

.PHONY: all clean
