// SPDX-License-Identifier: GPL-3.0-or-later
// The C++ standard library runtime (msvcp140) as MSVC-compiled code reaches
// it: exceptions the library throws for inline code, std::exception_ptr,
// the Concurrency task scheduler, and char streams and locales.
//
// Clang can't use Microsoft's STL headers here (none are installed), so
// this declares the exception classes the way <exception>/<stdexcept> lay
// them out (catches match by type name) and calls the stream and locale
// members by their decorated names through GetProcAddress, on objects laid
// out as the headers declare them.

extern "C" {
int printf(const char *, ...);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
__declspec(dllimport) void *__stdcall LoadLibraryA(const char *);
__declspec(dllimport) void *__stdcall GetProcAddress(void *, const char *);
__declspec(dllimport) void __stdcall Sleep(unsigned);
int _fltused;
}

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

// As vcruntime's <vcruntime_exception.h> declares them.
namespace std {
class exception {
  public:
    exception() : what_(nullptr), do_free_(false) {}
    virtual ~exception() {}
    virtual const char *what() const { return what_ ? what_ : "Unknown exception"; }
    const char *what_;
    bool do_free_;
};
class logic_error : public exception {};
class length_error : public logic_error {};
class out_of_range : public logic_error {};
class runtime_error : public exception {};
class _System_error : public runtime_error {};
class system_error : public _System_error {};
class bad_alloc : public exception {};
class bad_exception : public exception {};
} // namespace std

static void *msvcp;
template <class F> static F fn(const char *name) {
    F f = (F)GetProcAddress(msvcp, name);
    if (!f)
        printf("missing %s\n", name);
    return f;
}

static bool eq(const char *a, const char *b) {
    while (*a && *a == *b)
        a++, b++;
    return *a == *b;
}

// ---------------------------------------------------------------- exceptions

typedef void (*throw_msg)(const char *);
typedef void (*throw_code)(int);
typedef void (*throw_none)();

static void exceptions() {
    auto length_error = fn<throw_msg>("?_Xlength_error@std@@YAXPEBD@Z");
    auto out_of_range = fn<throw_msg>("?_Xout_of_range@std@@YAXPEBD@Z");
    auto bad_alloc = fn<throw_none>("?_Xbad_alloc@std@@YAXXZ");
    auto c_error = fn<throw_code>("?_Throw_C_error@std@@YAXH@Z");

    const char *what = nullptr;
    try {
        length_error("string too long");
    } catch (const std::length_error &e) {
        what = e.what();
    }
    CHECK(what && eq(what, "string too long"));

    bool as_logic = false, as_base = false;
    try {
        out_of_range("invalid vector subscript");
    } catch (const std::logic_error &e) {
        as_logic = eq(e.what(), "invalid vector subscript");
    }
    try {
        length_error("x");
    } catch (const std::exception &e) {
        as_base = eq(e.what(), "x");
    }
    CHECK(as_logic && as_base);

    bool wrong = false, right = false;
    try {
        try {
            bad_alloc();
        } catch (const std::logic_error &) {
            wrong = true;
        }
    } catch (const std::bad_alloc &e) {
        right = eq(e.what(), "bad allocation");
    }
    CHECK(!wrong && right);

    int code = 0;
    try {
        c_error(1); // _Thrd_busy
    } catch (const std::system_error &e) {
        code = *(const int *)((const char *)&e + 24);
    }
    CHECK(code == 16); // errc::device_or_resource_busy

    // Caught by value: a copy.
    try {
        out_of_range("copied");
    } catch (std::exception e) {
        what = e.what();
    }
    CHECK(eq(what, "copied"));

    auto uncaught = fn<bool (*)()>("?uncaught_exception@std@@YA_NXZ");
    CHECK(!uncaught());
}

// ---------------------------------------------------------------- exception_ptr

static int live, copies;
struct Tracked {
    int value;
    Tracked(int v) : value(v) { live++; }
    Tracked(const Tracked &o) : value(o.value) {
        live++;
        copies++;
    }
    ~Tracked() { live--; }
};

typedef void (*ptr_fn)(void *);
typedef void (*ptr_copy)(void *, const void *);
typedef void (*ptr_rethrow)(const void *);

static void exception_ptrs() {
    auto create = fn<ptr_fn>("?__ExceptionPtrCreate@@YAXPEAX@Z");
    auto destroy = fn<ptr_fn>("?__ExceptionPtrDestroy@@YAXPEAX@Z");
    auto copy = fn<ptr_copy>("?__ExceptionPtrCopy@@YAXPEAXPEBX@Z");
    auto current = fn<ptr_fn>("?__ExceptionPtrCurrentException@@YAXPEAX@Z");
    auto rethrow = fn<ptr_rethrow>("?__ExceptionPtrRethrow@@YAXPEBX@Z");

    void *p[2], *q[2];
    create(p);
    CHECK(p[0] == nullptr);
    current(p); // nothing being handled
    CHECK(p[0] == nullptr);

    try {
        throw Tracked(7);
    } catch (...) {
        current(p);
    }
    CHECK(p[0] != nullptr && live == 1); // the exception_ptr holds a copy
    copy(q, p);

    int seen = 0;
    try {
        rethrow(q);
    } catch (const Tracked &t) {
        seen = t.value;
    }
    CHECK(seen == 7 && live == 1);

    destroy(p);
    CHECK(live == 1); // q still holds it
    destroy(q);
    CHECK(live == 0 && copies >= 2);

    bool bad = false;
    create(p);
    try {
        rethrow(p);
    } catch (const std::bad_exception &) {
        bad = true;
    }
    CHECK(bad);
}

// ---------------------------------------------------------------- Concurrency

struct Chore {
    void *work;
    void (*callback)(void *);
    void *data;
};

static volatile long chore_ran;
static void chore_callback(void *data) { chore_ran = (long)(long long)data; }

// std::function<void()>'s implementation object, by hand.
struct FuncImpl;
struct FuncVtbl {
    void *copy, *move;
    void (*do_call)(FuncImpl *);
    void *target_type;
    void (*delete_this)(FuncImpl *, bool);
    void *get;
};
struct FuncImpl {
    const FuncVtbl *vt;
    int *counter;
};
static void func_call(FuncImpl *f) { ++*f->counter; }
static void func_delete(FuncImpl *f, bool) { *f->counter += 100; }

static void concurrency() {
    auto schedule = fn<int (*)(Chore *)>("?_Schedule_chore@details@Concurrency@@YAHPEAU_Threadpool_chore@12@@Z");
    auto release = fn<void (*)(Chore *)>("?_Release_chore@details@Concurrency@@YAXPEAU_Threadpool_chore@12@@Z");
    Chore chore = {nullptr, chore_callback, (void *)42};
    CHECK(schedule(&chore) == 0 && chore.work != nullptr);
    for (int i = 0; i < 200 && !chore_ran; i++)
        Sleep(5);
    CHECK(chore_ran == 42);
    release(&chore);
    CHECK(chore.work == nullptr);

    // _ContextCallback: no apartment to capture, so the call runs here.
    auto capture = fn<void (*)(void **)>("?_Capture@_ContextCallback@details@Concurrency@@AEAAXXZ");
    auto call = fn<void (*)(void **, void *, bool)>(
        "?_CallInContext@_ContextCallback@details@Concurrency@@QEBAXV?$function@$$A6AXXZ@std@@_N@Z");
    void *context = (void *)1;
    capture(&context);
    CHECK(context == nullptr);
    static const FuncVtbl vt = {nullptr, nullptr, func_call, nullptr, func_delete, nullptr};
    int counter = 0;
    void *function[8] = {};
    FuncImpl impl = {&vt, &counter};
    function[7] = &impl; // stored outside the object: "large"
    call(&context, function, false);
    CHECK(counter == 101); // called once, then destroyed by the callee
}

// ---------------------------------------------------------------- streams and locales

#define SB "?$basic_streambuf@DU?$char_traits@D@std@@@std@@"
#define IS "?$basic_istream@DU?$char_traits@D@std@@@std@@"
#define OS "?$basic_ostream@DU?$char_traits@D@std@@@std@@"
#define SBARG "PEAV?$basic_streambuf@DU?$char_traits@D@std@@@1@_N@Z"

// basic_streambuf<char>'s data members, after the vtable pointer.
struct Streambuf {
    void **vtbl;
    char *gfirst, *pfirst, **igfirst, **ipfirst, *gnext, *pnext, **ignext, **ipnext;
    int gcount, pcount;
    int *igcount, *ipcount;
    void *plocale;
};

// The "C" locale's ctype<char>: facet header, then _Ctypevec.
struct Ctype {
    void **vtbl;
    unsigned refs, page;
    const short *table;
};

static void streams() {
    // Locales.
    auto classic = fn<void **(*)()>("?classic@locale@std@@SAAEBV12@XZ");
    auto global = fn<void *(*)()>("?_Getgloballocale@locale@std@@CAPEAV_Locimp@12@XZ");
    auto id_index = fn<unsigned long long (*)(unsigned long long *)>("??Bid@locale@std@@QEAA_KXZ");
    auto ctype_id = fn<unsigned long long *>("?id@?$ctype@D@std@@2V0locale@2@A");
    void **loc = classic();
    CHECK(loc && *loc == global());
    unsigned long long index = id_index(ctype_id);
    // _Locimp: facet header, _Facetvec, _Facetcount...
    struct Locimp {
        void **vtbl;
        unsigned refs;
        Ctype **facets;
        unsigned long long count;
    } *imp = (Locimp *)*loc;
    CHECK(index > 0 && index < imp->count && imp->facets[index] != nullptr);
    Ctype *ctype = imp->facets[index];
    CHECK((ctype->table[' '] & 0x48) && (ctype->table['7'] & 0x4) && !(ctype->table['x'] & 0x48));
    // MSVC orders overloaded virtuals in reverse: tolower(char) is slot 4.
    auto tolower = (char (*)(Ctype *, char))ctype->vtbl[4];
    CHECK(tolower(ctype, 'Q') == 'q');
    unsigned long long fresh = 0;
    CHECK(id_index(&fresh) > index && fresh == id_index(&fresh));

    // A streambuf over fixed arrays (as a derived class would set it up).
    auto sb_ctor = fn<void (*)(Streambuf *)>("??0" SB "IEAA@XZ");
    auto sb_dtor = fn<void (*)(Streambuf *)>("??1" SB "UEAA@XZ");
    auto sputn = fn<long long (*)(Streambuf *, const char *, long long)>("?sputn@" SB "QEAA_JPEBD_J@Z");
    auto sputc = fn<int (*)(Streambuf *, char)>("?sputc@" SB "QEAAHD@Z");
    auto sgetc = fn<int (*)(Streambuf *)>("?sgetc@" SB "QEAAHXZ");
    auto sbumpc = fn<int (*)(Streambuf *)>("?sbumpc@" SB "QEAAHXZ");
    auto snextc = fn<int (*)(Streambuf *)>("?snextc@" SB "QEAAHXZ");
    Streambuf sb;
    sb_ctor(&sb);
    CHECK(sb.igfirst == &sb.gfirst && sb.ipcount == &sb.pcount && sb.plocale && sb.gnext == nullptr);
    CHECK(sgetc(&sb) == -1); // no buffer: underflow says EOF
    char input[] = "  -12.5e1 next";
    char output[32] = {};
    sb.gfirst = sb.gnext = input;
    sb.gcount = sizeof input - 1;
    sb.pfirst = sb.pnext = output;
    sb.pcount = sizeof output;
    CHECK(sbumpc(&sb) == ' ' && snextc(&sb) == '-' && sgetc(&sb) == '-');
    sb.gnext = input;
    sb.gcount = sizeof input - 1;
    CHECK(sputn(&sb, "ab", 2) == 2 && sputc(&sb, 'c') == 'c' && output[2] == 'c');

    // An ostream and an istream on it, each the complete object.
    auto os_ctor = fn<void *(*)(void *, Streambuf *, bool, int)>("??0" OS "QEAA@" SBARG);
    auto os_dtor = fn<void (*)(void *)>("??1" OS "UEAA@XZ");
    auto put_int = fn<void *(*)(void *, int)>("??6" OS "QEAAAEAV01@H@Z");
    auto put_bool = fn<void *(*)(void *, bool)>("??6" OS "QEAAAEAV01@_N@Z");
    auto flush = fn<void *(*)(void *)>("?flush@" OS "QEAAAEAV12@XZ");
    auto is_ctor = fn<void *(*)(void *, Streambuf *, bool, int)>("??0" IS "QEAA@" SBARG);
    auto is_dtor = fn<void (*)(void *)>("??1" IS "UEAA@XZ");
    auto get_double = fn<void *(*)(void *, double *)>("??5" IS "QEAAAEAV01@AEAN@Z");
    auto ios_dtor = fn<void (*)(void *)>("??1?$basic_ios@DU?$char_traits@D@std@@@std@@UEAA@XZ");
    auto good = fn<bool (*)(void *)>("?good@ios_base@std@@QEBA_NXZ");
    auto fail = fn<bool (*)(void *)>("?fail@ios_base@std@@QEBA_NXZ");

    alignas(8) char ostream[112] = {}, istream[120] = {};
    os_ctor(ostream, &sb, false, 1);
    // The virtual base: the vbtable's second entry is the offset to basic_ios.
    char *oios = ostream + ((int *)*(void **)ostream)[1];
    CHECK(good(oios) && *(int *)(oios + 24) == 0x201 && *(char *)(oios + 88) == ' ');
    *(long long *)(oios + 40) = 6; // width
    put_int(ostream, -42);
    *(int *)(oios + 24) |= 0x4000 | 0x40; // boolalpha, left
    *(long long *)(oios + 40) = 6;
    put_bool(ostream, true);
    *(int *)(oios + 24) = 0x800 | 0x8; // hex, showbase
    put_int(ostream, 255);
    flush(ostream);
    CHECK(eq(output, "abc   -42true  0xff"));
    CHECK(*(long long *)(oios + 40) == 0); // width resets

    is_ctor(istream, &sb, false, 1);
    char *iios = istream + ((int *)*(void **)istream)[1];
    double d = 0;
    get_double(istream, &d);
    CHECK(d == -125.0 && good(iios));
    get_double(istream, &d); // "next"
    CHECK(d == 0 && fail(iios));

    is_dtor(istream);
    ios_dtor(iios);
    os_dtor(ostream);
    ios_dtor(oios);
    sb_dtor(&sb);
}

int main() {
    msvcp = LoadLibraryA("msvcp140.dll");
    CHECK(msvcp != nullptr);
    exceptions();
    exception_ptrs();
    concurrency();
    streams();
    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}

extern "C" void start() { ExitProcess(main()); }
