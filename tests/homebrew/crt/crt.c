// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-in for a "real" title: an ordinary C program built against the
// mingw-w64 C runtime. It exercises what UWP/Xbox titles lean on first:
// CRT startup, stdio, the heap, strings, files, threads, synchronization
// and thread-local storage.

#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures;
#define CHECK(what, cond) do { int ok_ = (cond); printf("  %s %s\n", ok_ ? "ok  " : "FAIL", what); if (!ok_) failures++; } while (0)

static CRITICAL_SECTION lock;
static volatile LONG counter;
static long shared_total;
static DWORD tls_slot;

static DWORD WINAPI worker(LPVOID arg) {
    int id = (int)(INT_PTR)arg;
    TlsSetValue(tls_slot, (LPVOID)(INT_PTR)(id + 100));
    for (int i = 0; i < 1000; i++) {
        InterlockedIncrement(&counter);
        EnterCriticalSection(&lock);
        shared_total += id;
        LeaveCriticalSection(&lock);
    }
    return (int)(INT_PTR)TlsGetValue(tls_slot) == id + 100 ? 0 : 1;
}

int main(int argc, char **argv) {
    printf("crt stand-in: argc=%d, argv[0] set: %s\n", argc, argc > 0 && argv[0] ? "yes" : "no");

    char buf[64];
    snprintf(buf, sizeof buf, "%d-%s-%5.2f-%x", 42, "str", 3.14159, 255);
    CHECK("snprintf formats ints, strings, floats, hex", strcmp(buf, "42-str- 3.14-ff") == 0);

    char *p = malloc(1000);
    memset(p, 'a', 999);
    p[999] = 0;
    p = realloc(p, 4000);
    CHECK("malloc / memset / realloc", p && strlen(p) == 999);
    free(p);
    int *z = calloc(16, sizeof(int));
    int zero = 1;
    for (int i = 0; i < 16; i++) zero &= z[i] == 0;
    CHECK("calloc zeroes", zero);
    free(z);

    const char *path = "hematite-crt-test.txt";
    FILE *f = fopen(path, "wb");
    CHECK("fopen for writing", f != NULL);
    if (f) {
        fprintf(f, "line %d\n", 1);
        fputs("line 2\n", f);
        fclose(f);
    }
    f = fopen(path, "rb");
    char line[32] = {0};
    int lines = 0;
    while (f && fgets(line, sizeof line, f)) lines++;
    if (f) fclose(f);
    CHECK("write then read back a file", lines == 2 && strcmp(line, "line 2\n") == 0);
    CHECK("remove file", remove(path) == 0);

    InitializeCriticalSection(&lock);
    tls_slot = TlsAlloc();
    HANDLE threads[4];
    for (int i = 0; i < 4; i++) threads[i] = CreateThread(NULL, 0, worker, (LPVOID)(INT_PTR)(i + 1), 0, NULL);
    DWORD w = WaitForMultipleObjects(4, threads, TRUE, 10000);
    int thread_ok = w < WAIT_OBJECT_0 + 4;
    for (int i = 0; i < 4; i++) {
        DWORD code = 99;
        GetExitCodeThread(threads[i], &code);
        thread_ok &= code == 0;
        CloseHandle(threads[i]);
    }
    CHECK("4 threads ran with their own TLS values", thread_ok);
    CHECK("InterlockedIncrement from 4 threads", counter == 4000);
    CHECK("critical section protects shared data", shared_total == 1000L * (1 + 2 + 3 + 4));
    DeleteCriticalSection(&lock);

    HANDLE ev = CreateEventW(NULL, TRUE, FALSE, NULL);
    CHECK("event starts unsignaled", WaitForSingleObject(ev, 0) == WAIT_TIMEOUT);
    SetEvent(ev);
    CHECK("SetEvent signals", WaitForSingleObject(ev, 0) == WAIT_OBJECT_0);
    CloseHandle(ev);

    printf("%s\n", failures ? "some checks FAILED" : "all checks passed");
    return failures ? 1 : 0;
}
