// SPDX-License-Identifier: GPL-3.0-or-later
#include <windows.h>

int helper_mul(int a, int b);

int core_counter = 1000; /* exported data */
static volatile LONG attaches, thread_attaches;

int core_add(int a, int b) { return a + b + helper_mul(0, 0); }
int core_secret(void) { return 4242; } /* ordinal 42 only */
int core_attach_count(void) { return attaches; }
int core_thread_attach_count(void) { return thread_attaches; }

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)inst;
    if (reason == DLL_PROCESS_ATTACH) {
        InterlockedIncrement(&attaches);
        core_counter += reserved ? 1 : 100; /* static load: lpReserved != NULL */
    } else if (reason == DLL_THREAD_ATTACH) {
        InterlockedIncrement(&thread_attaches);
    }
    return TRUE;
}
