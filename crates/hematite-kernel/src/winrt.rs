// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows Runtime core: `HSTRING`, initialization and error reporting
//! (`api-ms-win-core-winrt-*`), plus the first C++/CX runtime
//! (`vccorlib140_app`) entry points.
//!
//! An `HSTRING` is an immutable, reference-counted UTF-16 string, documented
//! in `winstring.h`. NULL is the empty string. "Fast-pass" strings made by
//! `WindowsCreateStringReference` live in a caller-provided `HSTRING_HEADER`
//! (24 bytes on x64) and aren't reference counted; duplicating one makes a
//! heap copy.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::sync::atomic::{AtomicU32, Ordering};

use crate::ExportAddr;

type HRESULT = i32;
const S_OK: HRESULT = 0;
const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
const E_BOUNDS: HRESULT = 0x8000_000Bu32 as i32;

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
        WindowsCreateString,
        WindowsCreateStringReference,
        WindowsDeleteString,
        WindowsDuplicateString,
        WindowsGetStringRawBuffer,
        WindowsGetStringLen,
        WindowsIsStringEmpty,
        WindowsStringHasEmbeddedNull,
        WindowsConcatString,
        WindowsCompareStringOrdinal,
        WindowsSubstring,
        WindowsSubstringWithSpecifiedLength,
        RoInitialize,
        RoUninitialize,
        SetRestrictedErrorInfo,
        GetRestrictedErrorInfo,
        RoOriginateError,
        RoOriginateErrorW,
        RoReportUnhandledError,
        RoFailFastWithErrorContext,
    )
    .or_else(|| (name == "RoGetActivationFactory").then(crate::cx::ro_get_activation_factory_export))
}

/// `vccorlib140_app.dll` exports (C++/CX runtime), by mangled name.
pub fn resolve_vccorlib(name: &str) -> Option<ExportAddr> {
    if let Some(a) = crate::cx::resolve(name) {
        return Some(a);
    }
    match name {
        // HRESULT Platform::Details::InitializeData(int)
        "?InitializeData@Details@Platform@@YAJH@Z" => Some(cx_initialize_data as *const () as usize),
        // wchar_t** Platform::Details::GetCmdArguments(int* argc)
        "?GetCmdArguments@Details@Platform@@YAPEAPEA_WPEAH@Z" => Some(cx_get_cmd_arguments as *const () as usize),
        // void Platform::Details::UninitializeData(int)
        "?UninitializeData@Details@Platform@@YAXH@Z" => Some(cx_uninitialize_data as *const () as usize),
        _ => None,
    }
}

// ------------------------------------------------------------------ HSTRING

/// Our string header (exactly the 24 bytes of an HSTRING_HEADER):
/// flags, length in UTF-16 units, reference count, padding, buffer pointer.
#[repr(C)]
struct Header {
    flags: u32,
    len: u32,
    refs: AtomicU32,
    _pad: u32,
    buf: *const u16,
}

const _: () = assert!(std::mem::size_of::<Header>() == 24);

const FLAG_REFERENCE: u32 = 1;

type HSTRING = *mut Header;

static EMPTY: [u16; 1] = [0];

extern "C" {
    fn malloc(n: usize) -> *mut std::ffi::c_void;
    fn free(p: *mut std::ffi::c_void);
}

/// A new HSTRING holding `s` (NULL for empty), owned by the caller.
pub(crate) fn new_hstring(s: &str) -> usize {
    let w: Vec<u16> = s.encode_utf16().collect();
    unsafe { alloc_string(&w) as usize }
}

/// The contents of an HSTRING (empty for NULL).
pub(crate) unsafe fn hstring_to_string(h: usize) -> String {
    String::from_utf16_lossy(text(h as HSTRING))
}

/// Allocate a heap string: header and NUL-terminated buffer in one block.
unsafe fn alloc_string(text: &[u16]) -> HSTRING {
    if text.is_empty() {
        return std::ptr::null_mut();
    }
    let p = malloc(24 + (text.len() + 1) * 2) as *mut Header;
    if p.is_null() {
        return p;
    }
    let buf = (p as *mut u8).add(24) as *mut u16;
    std::ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len());
    *buf.add(text.len()) = 0;
    p.write(Header {
        flags: 0,
        len: text.len() as u32,
        refs: AtomicU32::new(1),
        _pad: 0,
        buf,
    });
    p
}

/// The string's UTF-16 contents (empty for NULL).
unsafe fn text<'a>(h: HSTRING) -> &'a [u16] {
    if h.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts((*h).buf, (*h).len as usize)
    }
}

unsafe extern "win64" fn WindowsCreateString(src: *const u16, len: u32, out: *mut HSTRING) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    if len == 0 {
        *out = std::ptr::null_mut();
        return S_OK;
    }
    if src.is_null() {
        return E_POINTER;
    }
    let h = alloc_string(std::slice::from_raw_parts(src, len as usize));
    if h.is_null() {
        return E_OUTOFMEMORY;
    }
    *out = h;
    S_OK
}

/// A fast-pass string over caller-owned, NUL-terminated memory.
unsafe extern "win64" fn WindowsCreateStringReference(
    src: *const u16,
    len: u32,
    header: *mut Header,
    out: *mut HSTRING,
) -> HRESULT {
    if out.is_null() || header.is_null() {
        return E_INVALIDARG;
    }
    if len == 0 {
        *out = std::ptr::null_mut();
        return S_OK;
    }
    if src.is_null() || *src.add(len as usize) != 0 {
        return E_INVALIDARG; // must be NUL-terminated at len
    }
    header.write(Header {
        flags: FLAG_REFERENCE,
        len,
        refs: AtomicU32::new(0),
        _pad: 0,
        buf: src,
    });
    *out = header;
    S_OK
}

unsafe extern "win64" fn WindowsDeleteString(h: HSTRING) -> HRESULT {
    if !h.is_null() && (*h).flags & FLAG_REFERENCE == 0 && (*h).refs.fetch_sub(1, Ordering::AcqRel) == 1 {
        free(h.cast());
    }
    S_OK
}

unsafe extern "win64" fn WindowsDuplicateString(h: HSTRING, out: *mut HSTRING) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    if h.is_null() {
        *out = h;
    } else if (*h).flags & FLAG_REFERENCE != 0 {
        let copy = alloc_string(text(h));
        if copy.is_null() {
            return E_OUTOFMEMORY;
        }
        *out = copy;
    } else {
        (*h).refs.fetch_add(1, Ordering::Relaxed);
        *out = h;
    }
    S_OK
}

unsafe extern "win64" fn WindowsGetStringRawBuffer(h: HSTRING, len: *mut u32) -> *const u16 {
    if !len.is_null() {
        *len = if h.is_null() { 0 } else { (*h).len };
    }
    if h.is_null() {
        EMPTY.as_ptr()
    } else {
        (*h).buf
    }
}

unsafe extern "win64" fn WindowsGetStringLen(h: HSTRING) -> u32 {
    if h.is_null() {
        0
    } else {
        (*h).len
    }
}

unsafe extern "win64" fn WindowsIsStringEmpty(h: HSTRING) -> i32 {
    i32::from(WindowsGetStringLen(h) == 0)
}

unsafe extern "win64" fn WindowsStringHasEmbeddedNull(h: HSTRING, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = i32::from(text(h).contains(&0));
    S_OK
}

unsafe extern "win64" fn WindowsConcatString(a: HSTRING, b: HSTRING, out: *mut HSTRING) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    if text(a).is_empty() {
        return WindowsDuplicateString(b, out);
    }
    if text(b).is_empty() {
        return WindowsDuplicateString(a, out);
    }
    let joined: Vec<u16> = text(a).iter().chain(text(b)).copied().collect();
    let h = alloc_string(&joined);
    if h.is_null() {
        return E_OUTOFMEMORY;
    }
    *out = h;
    S_OK
}

unsafe extern "win64" fn WindowsCompareStringOrdinal(a: HSTRING, b: HSTRING, result: *mut i32) -> HRESULT {
    if result.is_null() {
        return E_INVALIDARG;
    }
    *result = match text(a).cmp(text(b)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    S_OK
}

unsafe extern "win64" fn WindowsSubstringWithSpecifiedLength(
    h: HSTRING,
    start: u32,
    len: u32,
    out: *mut HSTRING,
) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let t = text(h);
    let (start, len) = (start as usize, len as usize);
    if start > t.len() || len > t.len() - start {
        return E_BOUNDS;
    }
    let s = alloc_string(&t[start..start + len]);
    if s.is_null() && len > 0 {
        return E_OUTOFMEMORY;
    }
    *out = s;
    S_OK
}

unsafe extern "win64" fn WindowsSubstring(h: HSTRING, start: u32, out: *mut HSTRING) -> HRESULT {
    let len = WindowsGetStringLen(h).saturating_sub(start);
    if start > WindowsGetStringLen(h) {
        return E_BOUNDS;
    }
    WindowsSubstringWithSpecifiedLength(h, start, len, out)
}

// ------------------------------------------------------------------ init and errors

/// Apartments don't exist here: every thread can use WinRT objects.
extern "win64" fn RoInitialize(_kind: u32) -> HRESULT {
    S_OK
}
extern "win64" fn RoUninitialize() {}

/// Restricted error info (rich error objects) isn't tracked yet.
extern "win64" fn SetRestrictedErrorInfo(_info: usize) -> HRESULT {
    S_OK
}
unsafe extern "win64" fn GetRestrictedErrorInfo(out: *mut usize) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    1 // S_FALSE: no error info
}

/// `RoOriginateError(HRESULT, HSTRING message)`: report for debugging, return TRUE.
unsafe extern "win64" fn RoOriginateError(hr: HRESULT, message: HSTRING) -> i32 {
    eprintln!(
        "hematite: guest WinRT error {:#010x}: {}",
        hr as u32,
        String::from_utf16_lossy(text(message))
    );
    1
}
unsafe extern "win64" fn RoOriginateErrorW(hr: HRESULT, len: u32, message: *const u16) -> i32 {
    let msg = if message.is_null() {
        String::new()
    } else {
        let n = if len == 0 {
            crate::crt::stdio::wstr(message).encode_utf16().count()
        } else {
            len as usize
        };
        String::from_utf16_lossy(std::slice::from_raw_parts(message, n))
    };
    eprintln!("hematite: guest WinRT error {:#010x}: {msg}", hr as u32);
    1
}

extern "win64" fn RoReportUnhandledError(_info: usize) -> HRESULT {
    S_OK
}

/// Unrecoverable WinRT error: report and end the process like Windows does.
extern "win64" fn RoFailFastWithErrorContext(hr: HRESULT) -> ! {
    eprintln!("hematite: guest WinRT fail-fast with HRESULT {:#010x}", hr as u32);
    crate::crt::stdio::flush_all();
    std::process::exit(hr)
}

// ------------------------------------------------------------------ C++/CX runtime

/// Called first thing by C++/CX programs. The runtime keeps no global data
/// that needs setting up here yet.
extern "win64" fn cx_initialize_data(_mode: i32) -> HRESULT {
    S_OK
}
extern "win64" fn cx_uninitialize_data(_mode: i32) {}

/// The wide command line, as `main(Platform::Array<String^>^)` wrappers want it.
unsafe extern "win64" fn cx_get_cmd_arguments(argc: *mut i32) -> *mut *mut u16 {
    let (n, argv) = crate::crt::wide_argv();
    if !argc.is_null() {
        *argc = n;
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    unsafe fn s(h: HSTRING) -> String {
        String::from_utf16_lossy(text(h))
    }

    #[test]
    fn create_duplicate_delete() {
        unsafe {
            let src = w("hematite");
            let mut h = std::ptr::null_mut();
            assert_eq!(WindowsCreateString(src.as_ptr(), 8, &mut h), S_OK);
            assert_eq!(s(h), "hematite");
            let mut d = std::ptr::null_mut();
            assert_eq!(WindowsDuplicateString(h, &mut d), S_OK);
            assert_eq!(d, h, "heap strings are shared by reference count");
            assert_eq!((*h).refs.load(Ordering::Relaxed), 2);
            WindowsDeleteString(d);
            let mut len = 0;
            let raw = WindowsGetStringRawBuffer(h, &mut len);
            assert_eq!((len, *raw.add(8)), (8, 0), "buffer is NUL-terminated");
            WindowsDeleteString(h);

            let mut empty = 1 as HSTRING;
            assert_eq!(WindowsCreateString(std::ptr::null(), 0, &mut empty), S_OK);
            assert!(empty.is_null());
            assert_eq!(WindowsIsStringEmpty(empty), 1);
            assert_eq!(*WindowsGetStringRawBuffer(empty, std::ptr::null_mut()), 0);
            assert_eq!(WindowsCreateString(std::ptr::null(), 3, &mut empty), E_POINTER);
        }
    }

    #[test]
    fn references_concat_compare_substring() {
        unsafe {
            let src = w("Xbox");
            let mut header = std::mem::MaybeUninit::<Header>::uninit();
            let mut r = std::ptr::null_mut();
            assert_eq!(
                WindowsCreateStringReference(src.as_ptr(), 4, header.as_mut_ptr(), &mut r),
                S_OK
            );
            let mut copy = std::ptr::null_mut();
            WindowsDuplicateString(r, &mut copy);
            assert_ne!(copy, r, "duplicating a fast-pass string copies it");
            assert_eq!(s(copy), "Xbox");

            let tail = w(" One");
            let mut t = std::ptr::null_mut();
            WindowsCreateString(tail.as_ptr(), 4, &mut t);
            let mut joined = std::ptr::null_mut();
            assert_eq!(WindowsConcatString(r, t, &mut joined), S_OK);
            assert_eq!(s(joined), "Xbox One");

            let mut order = 9;
            WindowsCompareStringOrdinal(r, joined, &mut order);
            assert_eq!(order, -1);
            WindowsCompareStringOrdinal(copy, r, &mut order);
            assert_eq!(order, 0);

            let mut sub = std::ptr::null_mut();
            assert_eq!(WindowsSubstringWithSpecifiedLength(joined, 5, 3, &mut sub), S_OK);
            assert_eq!(s(sub), "One");
            assert_eq!(WindowsSubstring(joined, 99, &mut sub), E_BOUNDS);
            for h in [copy, t, joined] {
                WindowsDeleteString(h);
            }
            WindowsDeleteString(r); // no-op for fast-pass strings
        }
    }
}
