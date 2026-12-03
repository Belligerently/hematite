// SPDX-License-Identifier: GPL-3.0-or-later
//! `<time.h>`: broken-down time, mktime and strftime.
//!
//! The Windows `struct tm` is the nine standard `int` fields; glibc's adds
//! `tm_gmtoff` and `tm_zone`, so we convert at the boundary and let the host
//! libc do the calendar and time-zone work.

#![allow(non_snake_case)]

use std::cell::Cell;
use std::ffi::c_char;

#[repr(C)]
#[derive(Clone, Copy)]
struct HostTm {
    f: [i32; 9],
    gmtoff: i64,
    zone: *const c_char,
}

extern "C" {
    fn localtime_r(t: *const i64, out: *mut HostTm) -> *mut HostTm;
    fn gmtime_r(t: *const i64, out: *mut HostTm) -> *mut HostTm;
    fn mktime(tm: *mut HostTm) -> i64;
    fn timegm(tm: *mut HostTm) -> i64;
    fn strftime(buf: *mut c_char, max: usize, fmt: *const c_char, tm: *const HostTm) -> usize;
}

/// Guest `struct tm`: sec, min, hour, mday, mon, year, wday, yday, isdst.
pub type Tm = [i32; 9];

fn host(tm: &Tm) -> HostTm {
    HostTm {
        f: *tm,
        gmtoff: 0,
        zone: std::ptr::null(),
    }
}

thread_local! {
    /// The per-thread buffer localtime()/gmtime() return, as in the MS CRT.
    static TM_BUF: Cell<Tm> = const { Cell::new([0; 9]) };
}

fn broken_down(t: i64, local: bool) -> Option<Tm> {
    let mut out = HostTm {
        f: [0; 9],
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    let r = unsafe {
        if local {
            localtime_r(&t, &mut out)
        } else {
            gmtime_r(&t, &mut out)
        }
    };
    (!r.is_null() && t >= 0).then_some(out.f)
}

unsafe fn into_buf(tm: Option<Tm>) -> *mut Tm {
    match tm {
        Some(v) => TM_BUF.with(|b| {
            b.set(v);
            b.as_ptr()
        }),
        None => std::ptr::null_mut(),
    }
}

pub unsafe extern "win64" fn _localtime64(t: *const i64) -> *mut Tm {
    into_buf(broken_down(*t, true))
}
pub unsafe extern "win64" fn _gmtime64(t: *const i64) -> *mut Tm {
    into_buf(broken_down(*t, false))
}
pub unsafe extern "win64" fn _localtime32(t: *const i32) -> *mut Tm {
    into_buf(broken_down(*t as i64, true))
}

/// The `_s` variants return an errno instead of a pointer.
pub unsafe extern "win64" fn _localtime64_s(out: *mut Tm, t: *const i64) -> i32 {
    match broken_down(*t, true) {
        Some(v) => {
            *out = v;
            0
        }
        None => 22, // EINVAL
    }
}
pub unsafe extern "win64" fn _gmtime64_s(out: *mut Tm, t: *const i64) -> i32 {
    match broken_down(*t, false) {
        Some(v) => {
            *out = v;
            0
        }
        None => 22,
    }
}

/// mktime normalizes the guest struct in place, like the C standard says.
pub unsafe extern "win64" fn _mktime64(tm: *mut Tm) -> i64 {
    let mut h = host(&*tm);
    let t = mktime(&mut h);
    if t != -1 {
        *tm = h.f;
    }
    t
}
pub unsafe extern "win64" fn _mkgmtime64(tm: *mut Tm) -> i64 {
    let mut h = host(&*tm);
    let t = timegm(&mut h);
    if t != -1 {
        *tm = h.f;
    }
    t
}

/// strftime. The MS-only `#` flag (`%#d`: no leading zeros) maps to glibc's `-`.
pub unsafe extern "win64" fn crt_strftime(buf: *mut c_char, max: usize, fmt: *const c_char, tm: *const Tm) -> usize {
    let f = std::ffi::CStr::from_ptr(fmt).to_bytes();
    let mut converted = Vec::with_capacity(f.len() + 1);
    let mut i = 0;
    while i < f.len() {
        converted.push(f[i]);
        if f[i] == b'%' && f.get(i + 1) == Some(&b'#') {
            converted.push(b'-');
            i += 1;
        }
        i += 1;
    }
    converted.push(0);
    // Fill in the zone (for %z and %Z) the way the host has it at this time.
    let mut h = host(&*tm);
    let mut probe = h;
    probe.f[8] = -1; // let mktime decide whether DST applies
    let t = mktime(&mut probe);
    let mut local = h;
    if !localtime_r(&t, &mut local).is_null() {
        h.gmtoff = local.gmtoff;
        h.zone = local.zone;
    }
    strftime(buf, max, converted.as_ptr().cast(), &h)
}
