// SPDX-License-Identifier: GPL-3.0-or-later
// An exception nobody catches: the unhandled-exception filter must see it,
// and the process must end with the exception code as its exit status.

#include <windows.h>
#include <stdio.h>

static LONG WINAPI filter(EXCEPTION_POINTERS *ep) {
    printf("filter saw %08lx with %lu parameter(s), first = %llu\n",
           ep->ExceptionRecord->ExceptionCode, ep->ExceptionRecord->NumberParameters,
           (unsigned long long)ep->ExceptionRecord->ExceptionInformation[0]);
    fflush(stdout);
    return EXCEPTION_EXECUTE_HANDLER;
}

int main(void) {
    SetUnhandledExceptionFilter(filter);
    ULONG_PTR arg = 1234;
    RaiseException(0xE0001234, 0, 1, &arg);
    printf("should not get here\n");
    return 0;
}
