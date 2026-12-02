// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-in for the kernel and C-runtime functions real UWP homebrew calls
// during startup: condition variables, one-time init, interlocked lists,
// directory search, file mappings, time conversion, system info, sscanf,
// strtok and strftime. Built against msvcrt's stdio (no mingw stdio).

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures;
#define CHECK(what, cond) do { int ok_ = (cond); printf("  %s %s\n", ok_ ? "ok  " : "FAIL", what); if (!ok_) failures++; } while (0)

static CRITICAL_SECTION cs;
static CONDITION_VARIABLE cv;
static int ready, consumed;

static DWORD WINAPI consumer(LPVOID arg) {
    (void)arg;
    EnterCriticalSection(&cs);
    while (!ready) SleepConditionVariableCS(&cv, &cs, INFINITE);
    consumed++;
    LeaveCriticalSection(&cs);
    return 0;
}

static INIT_ONCE once = INIT_ONCE_STATIC_INIT;

typedef struct { SLIST_ENTRY entry; int value; } Item;

static int write_file(const char *path, const char *text) {
    FILE *f = fopen(path, "wb");
    if (!f) return 0;
    fputs(text, f);
    fclose(f);
    return 1;
}

int main(void) {
    printf("kernel/CRT startup stand-in\n");

    /* Condition variables: 3 consumers wake on one WakeAll. */
    InitializeCriticalSection(&cs);
    InitializeConditionVariable(&cv);
    HANDLE t[3];
    for (int i = 0; i < 3; i++) t[i] = CreateThread(NULL, 0, consumer, NULL, 0, NULL);
    Sleep(50);
    EnterCriticalSection(&cs);
    ready = 1;
    LeaveCriticalSection(&cs);
    WakeAllConditionVariable(&cv);
    WaitForMultipleObjects(3, t, TRUE, 5000);
    CHECK("WakeAllConditionVariable releases every waiter", consumed == 3);
    EnterCriticalSection(&cs);
    BOOL timed = SleepConditionVariableCS(&cv, &cs, 20);
    LeaveCriticalSection(&cs);
    CHECK("SleepConditionVariableCS times out", !timed && GetLastError() == ERROR_TIMEOUT);

    /* One-time initialization. */
    BOOL pending = FALSE;
    void *ctx = NULL;
    InitOnceBeginInitialize(&once, 0, &pending, &ctx);
    int first = pending;
    if (pending) InitOnceComplete(&once, 0, (void *)0x1230);
    InitOnceBeginInitialize(&once, 0, &pending, &ctx);
    CHECK("InitOnceBeginInitialize/Complete run once and keep the context", first && !pending && ctx == (void *)0x1230);

    /* Interlocked singly linked list. */
    SLIST_HEADER head;
    InitializeSListHead(&head);
    Item a = {{0}, 1}, b = {{0}, 2};
    InterlockedPushEntrySList(&head, &a.entry);
    InterlockedPushEntrySList(&head, &b.entry);
    Item *top = (Item *)InterlockedPopEntrySList(&head);
    CHECK("SList push/pop is LIFO with the right depth", top == &b && QueryDepthSList(&head) == 1);

    /* Directories and FindFirstFile. */
    CreateDirectoryA("hematite-sys-test", NULL);
    write_file("hematite-sys-test\\one.txt", "1");
    write_file("hematite-sys-test\\two.txt", "22");
    write_file("hematite-sys-test\\skip.bin", "333");
    WIN32_FIND_DATAW fd;
    HANDLE fh = FindFirstFileW(L"hematite-sys-test\\*.txt", &fd);
    int txt = 0;
    if (fh != INVALID_HANDLE_VALUE) {
        do { txt++; } while (FindNextFileW(fh, &fd));
        FindClose(fh);
    }
    CHECK("FindFirstFileW/FindNextFileW with *.txt", txt == 2);
    WIN32_FILE_ATTRIBUTE_DATA attr;
    CHECK("GetFileAttributesExW reports size", GetFileAttributesExW(L"hematite-sys-test\\two.txt", GetFileExInfoStandard, &attr) && attr.nFileSizeLow == 2);
    CHECK("MoveFileW renames", MoveFileW(L"hematite-sys-test\\skip.bin", L"hematite-sys-test\\moved.bin"));

    /* SetEndOfFile and a file mapping. */
    HANDLE f = CreateFileA("hematite-sys-test\\map.dat", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    SetFilePointer(f, 8192, NULL, FILE_BEGIN);
    SetEndOfFile(f);
    CHECK("SetEndOfFile grows the file", GetFileSize(f, NULL) == 8192);
    HANDLE m = CreateFileMappingW(f, NULL, PAGE_READWRITE, 0, 0, NULL);
    char *view = m ? (char *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0) : NULL;
    if (view) strcpy(view, "written through a view");
    if (view) UnmapViewOfFile(view);
    if (m) CloseHandle(m);
    char back[32] = {0};
    DWORD got = 0;
    SetFilePointer(f, 0, NULL, FILE_BEGIN);
    ReadFile(f, back, 22, &got, NULL);
    CloseHandle(f);
    CHECK("file mapping writes reach the file", got == 22 && strcmp(back, "written through a view") == 0);

    HANDLE shm = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 65536, NULL);
    int *v1 = (int *)MapViewOfFile(shm, FILE_MAP_ALL_ACCESS, 0, 0, 0);
    int *v2 = (int *)MapViewOfFile(shm, FILE_MAP_ALL_ACCESS, 0, 0, 0);
    if (v1) v1[100] = 4242;
    CHECK("two views of shared memory see each other", v1 && v2 && v1 != v2 && v2[100] == 4242);

    DeleteFileA("hematite-sys-test\\one.txt");
    DeleteFileA("hematite-sys-test\\two.txt");
    DeleteFileA("hematite-sys-test\\moved.bin");
    DeleteFileA("hematite-sys-test\\map.dat");
    CHECK("RemoveDirectoryA on the emptied directory", RemoveDirectoryA("hematite-sys-test"));

    /* Time conversion and system information. */
    SYSTEMTIME st = {2026, 12, 0, 1, 13, 45, 30, 250}, back_st;
    FILETIME ft;
    SystemTimeToFileTime(&st, &ft);
    FileTimeToSystemTime(&ft, &back_st);
    CHECK("SYSTEMTIME -> FILETIME -> SYSTEMTIME round trip (Tuesday)", back_st.wYear == 2026 && back_st.wDayOfWeek == 2 && back_st.wHour == 13 && back_st.wMilliseconds == 250);
    SYSTEMTIME now;
    GetSystemTime(&now);
    CHECK("GetSystemTime is plausible", now.wYear >= 2026 && now.wMonth >= 1 && now.wMonth <= 12);
    OSVERSIONINFOA ver = {sizeof ver};
    CHECK("GetVersionExA reports Windows 10", GetVersionExA(&ver) && ver.dwMajorVersion == 10);
    MEMORYSTATUSEX mem = {sizeof mem};
    CHECK("GlobalMemoryStatusEx reports memory", GlobalMemoryStatusEx(&mem) && mem.ullTotalPhys > 0);
    WCHAR tmp[MAX_PATH];
    DWORD tl = GetTempPathW(MAX_PATH, tmp);
    CHECK("GetTempPathW ends with a backslash", tl > 0 && tmp[tl - 1] == L'\\');

    /* C runtime. */
    int x = 0, y = 0;
    char name[16] = {0};
    int n = sscanf("pos=12,-7 name:hematite", "pos=%d,%d name:%15s", &x, &y, name);
    CHECK("sscanf with literals, signs and a width", n == 3 && x == 12 && y == -7 && strcmp(name, "hematite") == 0);
    char csv[] = "a,b,,c";
    int tokens = 0;
    for (char *tok = strtok(csv, ","); tok; tok = strtok(NULL, ",")) tokens++;
    CHECK("strtok skips empty fields", tokens == 3);
    struct tm tm = {0};
    tm.tm_year = 126; tm.tm_mon = 11; tm.tm_mday = 1; tm.tm_hour = 12;
    time_t when = mktime(&tm);
    char date[32];
    strftime(date, sizeof date, "%Y-%m-%d", localtime(&when));
    CHECK("mktime/localtime/strftime", strcmp(date, "2026-12-01") == 0);
    srand(1);
    int r1 = rand();
    srand(1);
    CHECK("rand is repeatable for a seed", rand() == r1);
    char small[4];
    CHECK("strcpy_s refuses to overflow", strcpy_s(small, sizeof small, "toolong") != 0 && small[0] == 0);

    printf("%s\n", failures ? "some checks FAILED" : "all checks passed");
    return failures ? 1 : 0;
}
