// SPDX-License-Identifier: GPL-3.0-or-later
// Tiny homebrew "title" used to drive the hematite loader.
//
// Built freestanding with mingw-w64 and linked against an import library for
// kernelx.dll (the Xbox One flavour of kernel32), so it imports the same way a
// real title does. No C runtime: everything goes through kernelx.

#include <windows.h>

static void print(HANDLE out, const char *s) {
    DWORD n = 0, len = 0;
    while (s[len]) len++;
    WriteFile(out, s, len, &n, NULL);
}

static void print_u64(HANDLE out, unsigned long long v) {
    char buf[24];
    int i = sizeof buf - 1;
    buf[i] = 0;
    do { buf[--i] = (char)('0' + v % 10); v /= 10; } while (v && i > 0);
    print(out, &buf[i]);
}

static int failures;

// A table of absolute pointers forces the linker to emit DIR64 base
// relocations, so running at a non-preferred base tests the relocator.
static int add1(int x) { return x + 1; }
static int dbl(int x) { return x * 2; }
static int (*const ops[])(int) = { add1, dbl };
static const char *const greeting = "relocated pointer ok";

static void check(HANDLE out, const char *what, int ok) {
    print(out, ok ? "  ok   " : "  FAIL ");
    print(out, what);
    print(out, "\n");
    if (!ok) failures++;
}

int entry(void) {
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    print(out, "hello from an Xbox One-style homebrew title!\n");

    LARGE_INTEGER freq, t0, t1;
    check(out, "QueryPerformanceFrequency", QueryPerformanceFrequency(&freq) && freq.QuadPart > 0);
    QueryPerformanceCounter(&t0);
    Sleep(5);
    QueryPerformanceCounter(&t1);
    check(out, "Sleep(5) advanced the performance counter", t1.QuadPart > t0.QuadPart);

    HANDLE heap = GetProcessHeap();
    unsigned char *p = HeapAlloc(heap, HEAP_ZERO_MEMORY, 4096);
    int zeroed = p != NULL;
    for (int i = 0; p && i < 4096; i++) zeroed &= p[i] == 0;
    check(out, "HeapAlloc(HEAP_ZERO_MEMORY)", zeroed);
    check(out, "HeapFree", HeapFree(heap, 0, p));

    unsigned char *v = VirtualAlloc(NULL, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (v) { v[0] = 1; v[(1 << 20) - 1] = 2; }
    check(out, "VirtualAlloc 1 MiB read/write", v && v[0] == 1 && v[(1 << 20) - 1] == 2);
    check(out, "VirtualFree(MEM_RELEASE)", VirtualFree(v, 0, MEM_RELEASE));

    int (*volatile const *tbl)(int) = ops;
    check(out, "function pointer table (base relocations)", tbl[0](20) == 21 && tbl[1](20) == 40);
    check(out, "absolute string pointer (base relocations)", greeting[0] == 'r');

    SetLastError(1234);
    check(out, "SetLastError/GetLastError", GetLastError() == 1234);

    // TEB access through GS, exactly how real Windows code reads thread state.
    unsigned long long teb_self;
    __asm__ volatile("movq %%gs:0x30, %0" : "=r"(teb_self));
    check(out, "TEB self pointer via gs:[0x30]", teb_self != 0);

    print(out, "process id ");
    print_u64(out, GetCurrentProcessId());
    print(out, ", thread id ");
    print_u64(out, GetCurrentThreadId());
    print(out, "\n");

    print(out, failures ? "some checks FAILED\n" : "all checks passed\n");
    ExitProcess(failures ? 1 : 0);
    return 0;
}
