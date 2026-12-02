// SPDX-License-Identifier: GPL-3.0-or-later
// Reached only through core.dll's forwarder (core_mul = helper.helper_mul).
__declspec(dllexport) int helper_mul(int a, int b) { return a * b; }
