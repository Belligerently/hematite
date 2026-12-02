// SPDX-License-Identifier: GPL-3.0-or-later
// C++ exceptions through the Microsoft ABI. Freestanding: no C++ standard
// library, no CRT startup; only kernel32 and ucrtbase imports.

extern "C" {
int printf(const char *, ...);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
__declspec(dllimport) void *__stdcall CreateThread(void *, unsigned long long, unsigned long(__stdcall *)(void *),
                                                   void *, unsigned long, unsigned long *);
__declspec(dllimport) unsigned long __stdcall WaitForSingleObject(void *, unsigned long);
__declspec(dllimport) int __stdcall CloseHandle(void *);
void *malloc(unsigned long long);
void free(void *);
int _fltused; // the MSVC ABI expects the CRT to define it when floats are used
}

// No C++ standard library: the global allocator is ours too.
void *operator new(unsigned long long n) { return malloc(n); }
void operator delete(void *p) noexcept { free(p); }
void operator delete(void *p, unsigned long long) noexcept { free(p); }

static int failures;
#define CHECK(c)                                                  \
    do {                                                          \
        if (c)                                                    \
            printf("ok   %s\n", #c);                              \
        else {                                                    \
            printf("FAIL %s (line %d)\n", #c, __LINE__);          \
            failures++;                                           \
        }                                                         \
    } while (0)

// Live object count: every constructor/copy is matched by a destructor.
static int live, copies;

struct Tracked {
    int v;
    explicit Tracked(int v) : v(v) { live++; }
    Tracked(const Tracked &o) : v(o.v) { live++, copies++; }
    ~Tracked() { live--; }
};

struct Base {
    int b = 1;
    virtual ~Base() {}
    virtual int id() const { return 1; }
};
struct Other {
    int o = 2;
    virtual ~Other() {}
};
struct Derived : Base, Other {
    int d = 3;
    Tracked t{30};
    int id() const override { return 3; }
};

__declspec(noinline) static void thrower(int depth, int value) {
    Tracked guard(depth);
    if (depth == 0) throw Tracked(value);
    thrower(depth - 1, value);
}

static int by_value() {
    try {
        throw 42;
    } catch (int v) {
        return v;
    }
    return -1;
}

static int through_frames() {
    try {
        thrower(5, 7);
    } catch (Tracked &t) {
        return t.v + live * 100; // guards destroyed: only the exception is alive
    }
    return -1;
}

static int base_ref() {
    try {
        throw Derived();
    } catch (Other &o) { // second base: the reference is adjusted
        return o.o;
    } catch (Base &) {
        return -2;
    }
    return -1;
}

static int base_ptr() {
    Derived *d = new Derived();
    try {
        throw d;
    } catch (Other *o) {
        int ok = (void *)o != (void *)d && o->o == 2;
        delete d;
        return ok;
    }
    return -1;
}

static int skip_nonmatching() {
    int r = 0;
    try {
        try {
            throw 1.5;
        } catch (int) {
            r = -1;
        } catch (const char *) {
            r = -2;
        }
    } catch (double d) {
        r = d == 1.5 ? 1 : -3;
    }
    return r;
}

static int catch_all() {
    try {
        throw Tracked(5);
    } catch (...) {
        return live; // the exception object is alive during the catch
    }
    return -1;
}

static int string_literal() {
    try {
        throw "message";
    } catch (const char *s) {
        return s[0] == 'm' && s[6] == 'e';
    }
    return 0;
}

static int rethrow() {
    try {
        try {
            throw Tracked(11);
        } catch (Tracked &t) {
            t.v++;
            throw; // same object, modified
        }
    } catch (Tracked &t) {
        return t.v;
    }
    return -1;
}

static int throw_from_catch() {
    try {
        try {
            throw 1;
        } catch (int) {
            Tracked inner(1);
            throw Tracked(22); // replaces the first exception
        }
    } catch (Tracked &t) {
        return t.v;
    }
    return -1;
}

static int try_inside_catch() {
    int r = 0;
    try {
        throw 1;
    } catch (int a) {
        try {
            throw 2;
        } catch (int b) {
            r = a * 10 + b;
        }
        r = r * 10 + a;
    }
    return r; // 121
}

static int catch_by_value_copies() {
    copies = 0;
    try {
        throw Tracked(3);
    } catch (Tracked t) {
        return t.v + copies * 10;
    }
    return -1;
}

static int rethrow_caught_inside() {
    int r = 0;
    try {
        throw Tracked(4);
    } catch (Tracked &outer) {
        try {
            throw;
        } catch (Tracked &again) {
            r = &outer == &again; // same object
        }
        r += outer.v; // still valid after the inner catch ended
    }
    return r; // 5
}

static unsigned long __stdcall worker(void *arg) {
    int *result = (int *)arg;
    for (int i = 0; i < 100; i++) {
        try {
            thrower(3, i);
        } catch (Tracked &t) {
            *result += t.v == i;
        }
    }
    return 0;
}

int main() {
    CHECK(by_value() == 42);
    CHECK(through_frames() == 107);
    CHECK(live == 0);
    CHECK(base_ref() == 2);
    CHECK(base_ptr() == 1);
    CHECK(skip_nonmatching() == 1);
    CHECK(catch_all() == 1);
    CHECK(string_literal() == 1);
    CHECK(rethrow() == 12);
    CHECK(throw_from_catch() == 22);
    CHECK(try_inside_catch() == 121);
    CHECK(catch_by_value_copies() == 13);
    CHECK(rethrow_caught_inside() == 5);
    CHECK(live == 0);

    int caught = 0;
    for (int i = 0; i < 1000; i++) {
        try {
            thrower(2, i);
        } catch (Tracked &t) {
            caught += t.v == i;
        }
    }
    CHECK(caught == 1000);

    int result = 0;
    void *t = CreateThread(0, 0, worker, &result, 0, 0);
    WaitForSingleObject(t, 0xffffffff);
    CloseHandle(t);
    CHECK(result == 100);
    CHECK(live == 0);

    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}

extern "C" void start() { ExitProcess(main()); }
