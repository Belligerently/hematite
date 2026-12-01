// SPDX-License-Identifier: GPL-3.0-or-later
// Calls an import Hematite will never implement, to check that the loader
// reports it by name instead of crashing.

#include <windows.h>

__declspec(dllimport) void DeliberatelyMissing(void);

int entry(void) {
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD n;
    WriteFile(out, "about to call DeliberatelyMissing\n", 34, &n, NULL);
    DeliberatelyMissing();
    WriteFile(out, "should not get here\n", 20, &n, NULL);
    return 0;
}
