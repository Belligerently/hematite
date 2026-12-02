// SPDX-License-Identifier: GPL-3.0-or-later
// The C++/CX runtime (vccorlib140_app) as /ZW code reaches it. Clang can't
// compile C++/CX, so this declares the runtime's exports with matching
// Microsoft-ABI names and catches WinRT exceptions as plain pointers.

extern "C" {
int printf(const char *, ...);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
int _fltused; // the MSVC ABI expects the CRT to define it when floats are used
}

void __abi_WinRTraiseInvalidArgumentException();
void __abi_WinRTraiseCOMException(long hr);
long __abi_translateCurrentException(bool);
namespace Platform {
class Guid;
namespace Details {
class Heap {
  public:
    static void *Allocate(unsigned long long offset, unsigned long long size);
};
} // namespace Details
} // namespace Platform
long GetActivationFactoryByPCWSTR(void *name, Platform::Guid &iid, void **factory);
namespace Windows {
namespace Foundation {
struct Rect {
    // C++/CX properties: `rect.Right` calls Rect::Right::get().
    struct Right {
        float get();
    };
    struct Bottom {
        float get();
    };
};
} // namespace Foundation
} // namespace Windows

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

// A thrown Platform::Exception^ caught as void*: HRESULT at offset 64.
static unsigned hresult_of(void *e) { return *(unsigned *)((char *)e + 64); }

static unsigned raise_named() {
    try {
        __abi_WinRTraiseInvalidArgumentException();
    } catch (void *e) {
        return hresult_of(e);
    }
    return 0;
}

static unsigned raise_com(long hr) {
    try {
        __abi_WinRTraiseCOMException(hr);
    } catch (void *e) {
        // What generated WinRT method wrappers return to their caller.
        long translated = __abi_translateCurrentException(true);
        return translated == (long)hresult_of(e) ? hresult_of(e) : 1;
    }
    return 0;
}

struct Block {
    void *vtbl;
    int weak, strong;
    void *object;
    bool is_inline;
};

int main() {
    CHECK(raise_named() == 0x80070057u);
    CHECK(raise_com((long)0x8000FFFF) == 0x8000FFFFu);
    CHECK(raise_com((long)0x80004001) == 0x80004001u); // maps to NotImplementedException

    int caught = 0;
    for (int i = 0; i < 200; i++) {
        try {
            __abi_WinRTraiseCOMException((long)0x80004005);
        } catch (...) {
            caught++;
        }
    }
    CHECK(caught == 200);

    void *obj = Platform::Details::Heap::Allocate(8, 48);
    Block *block = *(Block **)((char *)obj + 8);
    CHECK(block->object == obj && block->strong == 1 && block->weak == 1 && block->is_inline);

    void *factory = (void *)1;
    unsigned char iid[16] = {0};
    long hr = GetActivationFactoryByPCWSTR((void *)L"Hematite.Test.NoSuchClass", *(Platform::Guid *)iid, &factory);
    CHECK((unsigned)hr == 0x80040154u && factory == 0);

    float rect[4] = {10, 20, 30, 40};
    CHECK(((Windows::Foundation::Rect::Right *)rect)->get() == 40.0f);
    CHECK(((Windows::Foundation::Rect::Bottom *)rect)->get() == 60.0f);

    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}

extern "C" void start() { ExitProcess(main()); }
