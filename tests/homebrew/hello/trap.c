// SPDX-License-Identifier: GPL-3.0-or-later
// Calls a kernelx export hematite does not implement yet, to check that the loader
// reports it by name instead of crashing.

#include <windows.h>

int entry(void) {
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD n;
    WriteFile(out, "about to call CreateEventW\n", 27, &n, NULL);
    CreateEventW(NULL, TRUE, FALSE, NULL);
    WriteFile(out, "should not get here\n", 20, &n, NULL);
    return 0;
}
