// SPDX-License-Identifier: GPL-3.0-or-later
//! Hand-declared libc bindings (std already links libc on Linux).

use std::ffi::{c_int, c_long, c_void};

pub const PROT_NONE: c_int = 0;
pub const PROT_READ: c_int = 1;
pub const PROT_WRITE: c_int = 2;
pub const PROT_EXEC: c_int = 4;
pub const MAP_PRIVATE: c_int = 0x02;
pub const MAP_ANONYMOUS: c_int = 0x20;
pub const MAP_FIXED_NOREPLACE: c_int = 0x10_0000;
pub const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

pub const SYS_ARCH_PRCTL: c_long = 158;
pub const ARCH_SET_GS: c_long = 0x1001;
pub const SYS_GETTID: c_long = 186;

extern "C" {
    pub fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
    pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    pub fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
    pub fn syscall(num: c_long, ...) -> c_long;
    pub fn getpid() -> c_int;
}

/// Anonymous read/write mapping, optionally at an exact address.
pub fn map_anon(addr: usize, len: usize, exact: bool) -> Option<*mut u8> {
    let flags = MAP_PRIVATE | MAP_ANONYMOUS | if exact { MAP_FIXED_NOREPLACE } else { 0 };
    let p = unsafe { mmap(addr as *mut c_void, len, PROT_READ | PROT_WRITE, flags, -1, 0) };
    if p == MAP_FAILED || (exact && p as usize != addr) {
        if p != MAP_FAILED {
            unsafe { munmap(p, len) };
        }
        return None;
    }
    Some(p as *mut u8)
}
