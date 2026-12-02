// SPDX-License-Identifier: GPL-3.0-or-later
#include <windows.h>
#include <stdexcept>
#include <string>

static int loaded;

extern "C" __declspec(dllexport) int plugin_value(void) { return loaded ? 7 : -1; }

// Throws and catches inside the DLL (its own unwind tables and handler).
extern "C" __declspec(dllexport) int plugin_inner_throw(int x) {
    try {
        if (x > 0) throw std::runtime_error("inner " + std::to_string(x));
    } catch (const std::exception &e) {
        return (int)std::string(e.what()).size();
    }
    return 0;
}

// Lets an exception escape into the caller's frames.
extern "C" __declspec(dllexport) void plugin_throw(int code) { throw code; }

BOOL WINAPI DllMain(HINSTANCE, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_ATTACH) loaded = reserved ? 2 : 1; /* dynamic load: NULL */
    return TRUE;
}
