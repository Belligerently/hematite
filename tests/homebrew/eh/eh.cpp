// SPDX-License-Identifier: GPL-3.0-or-later
// Exception-handling stand-in. GCC's x86-64 Windows target implements C++
// exceptions on top of Windows SEH (RaiseException, RtlUnwindEx,
// RtlVirtualUnwind, RtlLookupFunctionEntry, RtlCaptureContext), so this
// exercises the same table-based unwinding MSVC-built titles rely on.

#include <windows.h>
#include <cstdio>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>

static int failures;
#define CHECK(what, cond) do { bool ok_ = (cond); std::printf("  %s %s\n", ok_ ? "ok  " : "FAIL", what); if (!ok_) failures++; } while (0)

static int alive;
struct Guard {
    int *log;
    int id;
    Guard(int *l, int i) : log(l), id(i) { alive++; }
    ~Guard() { alive--; *log = *log * 10 + id; }
};

__attribute__((noinline)) static void level3(int *log) {
    Guard g(log, 3);
    throw std::runtime_error("deep failure");
}
__attribute__((noinline)) static void level2(int *log) {
    Guard g(log, 2);
    std::vector<std::string> v(8, "heap allocations unwound too");
    level3(log);
}
__attribute__((noinline)) static void level1(int *log) {
    Guard g(log, 1);
    level2(log);
}

__attribute__((noinline)) static int thrower(int x) {
    if (x > 0) throw x;
    return x;
}

struct Explosive {
    ~Explosive() {
        // An exception thrown and caught entirely inside a destructor that
        // runs during unwinding must not disturb the outer exception.
        try { thrower(5); } catch (int) {}
    }
};

static DWORD WINAPI thread_main(LPVOID) {
    try {
        thrower(7);
    } catch (int v) {
        return v == 7 ? 0 : 1;
    }
    return 2;
}

int main() {
    std::printf("exception-handling stand-in\n");

    try { thrower(42); CHECK("throw int", false); } catch (int v) { CHECK("throw int, catch in same function", v == 42); }

    int log = 0;
    try {
        level1(&log);
        CHECK("throw across frames", false);
    } catch (const std::exception &e) {
        CHECK("std::runtime_error across 3 frames, caught as std::exception&", std::strcmp(e.what(), "deep failure") == 0);
    }
    CHECK("destructors ran innermost-first during unwinding", log == 321);
    CHECK("no objects leaked", alive == 0);

    bool rethrown = false;
    try {
        try { thrower(1); } catch (int) { throw; }
    } catch (int v) { rethrown = v == 1; }
    CHECK("rethrow with throw;", rethrown);

    bool any = false;
    try { throw std::string("anything"); } catch (...) { any = true; }
    CHECK("catch (...)", any);

    bool outer = false;
    try {
        Explosive e;
        thrower(9);
    } catch (int v) { outer = v == 9; }
    CHECK("nested throw/catch inside a destructor during unwinding", outer);

    HANDLE t = CreateThread(nullptr, 0, thread_main, nullptr, 0, nullptr);
    WaitForSingleObject(t, INFINITE);
    DWORD code = 99;
    GetExitCodeThread(t, &code);
    CloseHandle(t);
    CHECK("throw and catch on another thread", code == 0);

    int caught = 0;
    for (int i = 0; i < 1000; i++) {
        try { thrower(i + 1); } catch (int) { caught++; }
    }
    CHECK("1000 throws in a loop", caught == 1000);

    std::printf("%s\n", failures ? "some checks FAILED" : "all checks passed");
    return failures ? 1 : 0;
}
