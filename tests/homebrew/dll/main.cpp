// SPDX-License-Identifier: GPL-3.0-or-later
// Guest DLL loading: implicit imports, data, ordinals, forwarders, DllMain,
// thread attach, LoadLibrary/GetProcAddress and exceptions across modules.
#include <windows.h>
#include <stdio.h>
#include <string.h>

extern "C" {
__declspec(dllimport) int core_add(int, int); /* so &core_add is the DLL address, not a thunk */
__declspec(dllimport) extern int core_counter;
int core_attach_count(void);
int core_thread_attach_count(void);
int core_mul(int, int);
}

static int failures;
#define CHECK(c) do { if (c) printf("ok   %s\n", #c); else { printf("FAIL %s (line %d)\n", #c, __LINE__); failures++; } } while (0)

static DWORD WINAPI worker(LPVOID) { return 0; }

int main() {
    CHECK(core_add(2, 3) == 5);
    CHECK(core_mul(6, 7) == 42);                 /* forwarder to helper.dll */
    CHECK(core_counter == 1001);                 /* DllMain ran, static load */
    CHECK(core_attach_count() == 1);

    HMODULE core = GetModuleHandleA("core.dll");
    CHECK(core != NULL);
    typedef int (*int_fn)(void);
    int_fn secret = (int_fn)GetProcAddress(core, MAKEINTRESOURCEA(42));
    CHECK(secret && secret() == 4242);           /* ordinal-only export */
    CHECK(GetProcAddress(core, "core_add") == (FARPROC)core_add);
    CHECK(GetProcAddress(core, "no_such_export") == NULL);
    char path[MAX_PATH];
    DWORD n = GetModuleFileNameA(core, path, sizeof path);
    CHECK(n > 8 && _stricmp(path + n - 8, "core.dll") == 0);

    int before = core_thread_attach_count();
    HANDLE t = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    CHECK(core_thread_attach_count() == before + 1);

    CHECK(LoadLibraryA("not_shipped.dll") == NULL);
    HMODULE plugin = LoadLibraryA("PLUGIN.DLL");   /* case-insensitive lookup */
    CHECK(plugin != NULL);
    CHECK(LoadLibraryA("plugin") == plugin);       /* ".dll" implied, loaded once */
    int_fn value = (int_fn)GetProcAddress(plugin, "plugin_value");
    CHECK(value && value() == 7);                  /* DllMain ran, dynamic load */

    typedef int (*inner_fn)(int);
    inner_fn inner = (inner_fn)GetProcAddress(plugin, "plugin_inner_throw");
    CHECK(inner && inner(12345) == 11);            /* "inner 12345" */

    typedef void (*throw_fn)(int);
    throw_fn thrower = (throw_fn)GetProcAddress(plugin, "plugin_throw");
    int caught = 0;
    try {
        thrower(99);
    } catch (int v) {
        caught = v;
    }
    CHECK(caught == 99);                           /* thrown in plugin, caught here */
    CHECK(FreeLibrary(plugin));

    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}
