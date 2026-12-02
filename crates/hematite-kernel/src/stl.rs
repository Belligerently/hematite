// SPDX-License-Identifier: GPL-3.0-or-later
//! `msvcp140*.dll`: the C++ standard library's exported runtime.
//!
//! Most of its exports are C++ class members (iostreams, locales, the
//! Concurrency runtime). This module starts with the plain C threading
//! layer behind `std::mutex` and `std::condition_variable` (`_Mtx_*`,
//! `_Cnd_*`), whose behavior is described by Microsoft's open-source STL
//! (Apache-2.0 WITH LLVM-exception).
//!
//! `_Mtx_t`/`_Cnd_t` point at storage inside the guest's objects; we key our
//! own locks and condition variables by that address, like CRITICAL_SECTION.

#![allow(non_snake_case)]

use crate::{handles, sync, ExportAddr};

/// `_Thrd_result::_Success`
const THRD_SUCCESS: i32 = 0;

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
        _Mtx_init_in_situ,
        _Mtx_destroy_in_situ,
        _Mtx_lock,
        _Mtx_trylock,
        _Mtx_unlock,
        _Mtx_current_owns,
        _Cnd_init_in_situ,
        _Cnd_destroy_in_situ,
        _Cnd_wait,
        _Cnd_signal,
        _Cnd_broadcast,
        _To_wide,
    )
}

extern "win64" fn _Mtx_init_in_situ(mtx: usize, _kind: i32) {
    handles::crit_init(mtx);
}
extern "win64" fn _Mtx_destroy_in_situ(mtx: usize) {
    handles::crit_delete(mtx);
}
extern "win64" fn _Mtx_lock(mtx: usize) -> i32 {
    handles::crit_enter(mtx, false);
    THRD_SUCCESS
}
/// Returns `_Thrd_busy` (3) when the mutex is held elsewhere.
extern "win64" fn _Mtx_trylock(mtx: usize) -> i32 {
    if handles::crit_enter(mtx, true) {
        THRD_SUCCESS
    } else {
        3
    }
}
extern "win64" fn _Mtx_unlock(mtx: usize) -> i32 {
    handles::crit_leave(mtx);
    THRD_SUCCESS
}
extern "win64" fn _Mtx_current_owns(mtx: usize) -> i32 {
    i32::from(handles::crit_owned_by_current(mtx))
}

extern "win64" fn _Cnd_init_in_situ(_cnd: usize) {}
extern "win64" fn _Cnd_destroy_in_situ(_cnd: usize) {}
extern "win64" fn _Cnd_wait(cnd: usize, mtx: usize) -> i32 {
    sync::condvar_sleep(cnd, mtx, u32::MAX);
    THRD_SUCCESS
}
extern "win64" fn _Cnd_signal(cnd: usize) -> i32 {
    sync::condvar_wake(cnd, false);
    THRD_SUCCESS
}
extern "win64" fn _Cnd_broadcast(cnd: usize) -> i32 {
    sync::condvar_wake(cnd, true);
    THRD_SUCCESS
}

/// `wchar_t* _To_wide(const char* src, wchar_t* dst)`: narrow path to wide
/// (ANSI code page; the destination holds MAX_PATH characters).
unsafe extern "win64" fn _To_wide(src: *const u8, dst: *mut u16) -> *mut u16 {
    let bytes = std::ffi::CStr::from_ptr(src.cast()).to_bytes();
    let n = bytes.len().min(259);
    for (i, &b) in bytes[..n].iter().enumerate() {
        *dst.add(i) = b as u16;
    }
    *dst.add(n) = 0;
    dst
}
