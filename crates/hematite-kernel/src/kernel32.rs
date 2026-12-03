// SPDX-License-Identifier: GPL-3.0-or-later
//! kernelx / kernel32 / kernelbase exports.
//!
//! Every function here is `extern "win64"` and called directly by guest code.
//! Pointer arguments come from the guest and are trusted the same way Windows
//! trusts them (a bad pointer crashes the title, as it would on hardware).

#![allow(non_snake_case)]

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::io::Write;
use std::sync::Mutex;

use crate::handles::{self, Handle, INVALID_HANDLE_VALUE};
use crate::sys;
use crate::ExportAddr;

/// Win32 `BOOL` (keeps the Windows name on purpose).
#[allow(clippy::upper_case_acronyms)]
pub(crate) type BOOL = i32;
pub(crate) const TRUE: BOOL = 1;
pub(crate) const FALSE: BOOL = 0;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;

thread_local! {
    static LAST_ERROR: Cell<u32> = const { Cell::new(0) };
}

pub(crate) fn set_error(e: u32) {
    LAST_ERROR.with(|c| c.set(e));
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => Some($f as *const () as usize),)*
                _ => None,
            }
        };
    }
    table!(
        GetStdHandle,
        WriteConsoleA,
        WriteConsoleW,
        ExitProcess,
        TerminateProcess,
        GetLastError,
        SetLastError,
        GetCurrentProcess,
        GetCurrentThread,
        GetCurrentProcessId,
        GetCurrentThreadId,
        Sleep,
        SleepEx,
        SwitchToThread,
        QueryPerformanceCounter,
        QueryPerformanceFrequency,
        GetTickCount,
        GetTickCount64,
        OutputDebugStringA,
        GetProcessHeap,
        HeapAlloc,
        HeapReAlloc,
        HeapFree,
        HeapSize,
        VirtualAlloc,
        VirtualFree,
    )
    .or_else(|| crate::sync::resolve(name))
    .or_else(|| crate::files::resolve(name))
    .or_else(|| crate::process::resolve(name))
    .or_else(|| crate::seh::resolve(name))
    .or_else(|| crate::system::resolve(name))
    .or_else(|| crate::winrt::resolve(name))
    .or_else(|| crate::compat::resolve(name))
}

// ---------------------------------------------------------------- console / files

extern "win64" fn GetStdHandle(which: u32) -> Handle {
    handles::std_handle(which).unwrap_or_else(|| {
        set_error(ERROR_INVALID_PARAMETER);
        INVALID_HANDLE_VALUE
    })
}

unsafe extern "win64" fn WriteConsoleA(
    h: Handle,
    buf: *const c_void,
    len: u32,
    written: *mut u32,
    _reserved: *mut c_void,
) -> BOOL {
    let Some(fd) = handles::std_fd_of(h) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let n = sys::write(fd, buf, len as usize);
    if !written.is_null() {
        *written = n.max(0) as u32;
    }
    BOOL::from(n >= 0)
}

unsafe extern "win64" fn WriteConsoleW(
    h: Handle,
    buf: *const u16,
    len: u32,
    written: *mut u32,
    _reserved: *mut c_void,
) -> BOOL {
    let Some(fd) = handles::std_fd_of(h) else {
        set_error(ERROR_INVALID_HANDLE);
        return FALSE;
    };
    let text = String::from_utf16_lossy(std::slice::from_raw_parts(buf, len as usize));
    let n = sys::write(fd, text.as_ptr().cast(), text.len());
    if !written.is_null() {
        *written = if n >= 0 { len } else { 0 };
    }
    BOOL::from(n >= 0)
}

extern "win64" fn OutputDebugStringA(s: *const c_char) {
    if s.is_null() {
        return;
    }
    let msg = unsafe { CStr::from_ptr(s) }.to_string_lossy();
    let _ = write!(std::io::stderr(), "[guest debug] {msg}");
}

// ---------------------------------------------------------------- process / thread

extern "win64" fn ExitProcess(code: u32) -> ! {
    crate::crt::stdio::flush_all();
    std::process::exit(code as i32)
}

extern "win64" fn GetLastError() -> u32 {
    LAST_ERROR.with(|c| c.get())
}

extern "win64" fn SetLastError(e: u32) {
    set_error(e)
}

extern "win64" fn GetCurrentProcess() -> Handle {
    handles::CURRENT_PROCESS
}

extern "win64" fn GetCurrentThread() -> Handle {
    handles::CURRENT_THREAD
}

extern "win64" fn GetCurrentProcessId() -> u32 {
    unsafe { sys::getpid() as u32 }
}

extern "win64" fn GetCurrentThreadId() -> u32 {
    unsafe { sys::syscall(sys::SYS_GETTID) as u32 }
}

extern "win64" fn Sleep(ms: u32) {
    SleepEx(ms, FALSE);
}

extern "win64" fn SleepEx(ms: u32, _alertable: BOOL) -> u32 {
    if ms == 0 {
        unsafe { sys::sched_yield() };
    } else if ms != u32::MAX {
        let ts = sys::timespec {
            tv_sec: (ms / 1000) as i64,
            tv_nsec: (ms % 1000) as i64 * 1_000_000,
        };
        unsafe { sys::nanosleep(&ts, std::ptr::null_mut()) };
    } else {
        loop {
            std::thread::park();
        }
    }
    0
}

extern "win64" fn SwitchToThread() -> BOOL {
    unsafe { sys::sched_yield() };
    TRUE
}

// ---------------------------------------------------------------- time

/// Same 10 MHz tick rate as current Windows / Xbox.
const QPC_FREQUENCY: i64 = 10_000_000;

extern "win64" fn QueryPerformanceCounter(out: *mut i64) -> BOOL {
    unsafe { *out = (sys::monotonic_ns() / 100) as i64 };
    TRUE
}

extern "win64" fn QueryPerformanceFrequency(out: *mut i64) -> BOOL {
    unsafe { *out = QPC_FREQUENCY };
    TRUE
}

extern "win64" fn GetTickCount() -> u32 {
    GetTickCount64() as u32
}

extern "win64" fn GetTickCount64() -> u64 {
    sys::monotonic_ns() / 1_000_000
}

// ---------------------------------------------------------------- heap

pub(crate) const PROCESS_HEAP: Handle = 0x2000;
const HEAP_ZERO_MEMORY: u32 = 0x8;

extern "win64" fn GetProcessHeap() -> Handle {
    PROCESS_HEAP
}

/// Zero the allocator's slack past `size`, so growing the block later with
/// HEAP_ZERO_MEMORY (which zeroes from the old usable size) leaves no
/// stale bytes between the old requested size and the new one.
unsafe fn zero_slack(p: *mut c_void, size: usize) {
    if !p.is_null() {
        let usable = sys::malloc_usable_size(p);
        if usable > size {
            std::ptr::write_bytes((p as *mut u8).add(size), 0, usable - size);
        }
    }
}

extern "win64" fn HeapAlloc(_heap: Handle, flags: u32, size: usize) -> *mut c_void {
    let p = unsafe {
        if flags & HEAP_ZERO_MEMORY != 0 {
            sys::calloc(1, size.max(1))
        } else {
            let p = sys::malloc(size.max(1));
            zero_slack(p, size);
            p
        }
    };
    if p.is_null() {
        set_error(ERROR_NOT_ENOUGH_MEMORY);
    }
    p
}

extern "win64" fn HeapReAlloc(_heap: Handle, flags: u32, p: *mut c_void, size: usize) -> *mut c_void {
    let old = if p.is_null() {
        0
    } else {
        unsafe { sys::malloc_usable_size(p) }
    };
    let n = unsafe { sys::realloc(p, size.max(1)) };
    if n.is_null() {
        set_error(ERROR_NOT_ENOUGH_MEMORY);
    } else {
        if flags & HEAP_ZERO_MEMORY != 0 && size > old {
            unsafe { std::ptr::write_bytes((n as *mut u8).add(old), 0, size - old) };
        }
        unsafe { zero_slack(n, size) };
    }
    n
}

extern "win64" fn HeapFree(_heap: Handle, _flags: u32, p: *mut c_void) -> BOOL {
    unsafe { sys::free(p) };
    TRUE
}

extern "win64" fn HeapSize(_heap: Handle, _flags: u32, p: *const c_void) -> usize {
    unsafe { sys::malloc_usable_size(p as *mut c_void) }
}

// ---------------------------------------------------------------- virtual memory

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;

/// Reservation base -> size, so VirtualFree(MEM_RELEASE) with size 0 works.
static RESERVATIONS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

fn page_prot(protect: u32) -> i32 {
    use sys::*;
    match protect & 0xff {
        0x01 => PROT_NONE,
        0x02 => PROT_READ,
        0x04 | 0x08 => PROT_READ | PROT_WRITE,
        0x10 => PROT_EXEC,
        0x20 => PROT_READ | PROT_EXEC,
        0x40 | 0x80 => PROT_READ | PROT_WRITE | PROT_EXEC,
        _ => PROT_READ | PROT_WRITE,
    }
}

fn page_round(n: usize) -> usize {
    (n + 0xfff) & !0xfff
}

extern "win64" fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void {
    if size == 0 {
        set_error(ERROR_INVALID_PARAMETER);
        return std::ptr::null_mut();
    }
    let size = page_round(size);
    let prot = if kind & MEM_COMMIT != 0 {
        page_prot(protect)
    } else {
        sys::PROT_NONE
    };

    // Committing pages inside an existing reservation.
    if !addr.is_null() && kind & MEM_RESERVE == 0 {
        // Every page the range touches, even when `addr` isn't page-aligned.
        let base = (addr as usize) & !0xfff;
        let size = page_round(addr as usize + size) - base;
        if unsafe { sys::mprotect(base as *mut c_void, size, prot) } != 0 {
            set_error(ERROR_INVALID_PARAMETER);
            return std::ptr::null_mut();
        }
        return base as *mut c_void;
    }

    let mut flags = sys::MAP_PRIVATE | sys::MAP_ANONYMOUS | sys::MAP_NORESERVE;
    if !addr.is_null() {
        flags |= sys::MAP_FIXED_NOREPLACE;
    }
    let p = unsafe { sys::mmap(addr, size, prot, flags, -1, 0) };
    if p == sys::MAP_FAILED {
        set_error(ERROR_NOT_ENOUGH_MEMORY);
        return std::ptr::null_mut();
    }
    RESERVATIONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(p as usize, size);
    p
}

extern "win64" fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> BOOL {
    if kind & MEM_RELEASE != 0 {
        let len = RESERVATIONS
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|m| m.remove(&(addr as usize)));
        let Some(len) = len else {
            set_error(ERROR_INVALID_PARAMETER);
            return FALSE;
        };
        unsafe { sys::munmap(addr, len) };
        TRUE
    } else if kind & MEM_DECOMMIT != 0 {
        let base = (addr as usize) & !0xfff;
        // Size 0 decommits the whole reservation starting at `addr`.
        let len = if size == 0 {
            RESERVATIONS
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|m| m.get(&base).copied())
                .unwrap_or(0)
        } else {
            page_round(addr as usize + size) - base
        };
        extern "C" {
            fn madvise(addr: *mut c_void, len: usize, advice: i32) -> i32;
        }
        unsafe {
            sys::mprotect(base as *mut c_void, len, sys::PROT_NONE);
            // Recommitted pages read as zero, and the memory goes back to the OS.
            madvise(base as *mut c_void, len, 4); // MADV_DONTNEED
        }
        TRUE
    } else {
        set_error(ERROR_INVALID_PARAMETER);
        FALSE
    }
}

/// Only the current process can be ended.
extern "win64" fn TerminateProcess(h: Handle, code: u32) -> BOOL {
    if h == handles::CURRENT_PROCESS {
        crate::crt::stdio::flush_all();
        std::process::exit(code as i32)
    }
    set_error(5); // ERROR_ACCESS_DENIED
    FALSE
}
